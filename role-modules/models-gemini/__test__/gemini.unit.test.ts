// The client against a fake Gemini API: the request it writes held equal to
// the one the repository's provider (packages/model-providers/providers/gemini.ts)
// sends through the Google SDK, the replies it reads held equal to the
// provider's assembly of the same chunks, and the retries of
// packages/anthropic/behaviour.json (the numbers the shared client retries by).

import { HOST_CALL_ENDED, HOST_CALL_PAST_DEADLINE } from '@listen-fire/module-kit/retry_fetch';

import behaviour from '../behaviour.json';
import { fakeGemini, FAKE_TEXT } from './fake_vendor';
import { chatProviderOf } from '@listen-fire/model-providers/chat';
import { assertSchemaIsNotRecursive, toAnthropicMessage } from '@listen-fire/model-providers/providers/gemini';
import { BEHAVIOUR_BACKOFF, ChatFailure, chatDetailed, chatStructured, vendorWaitMs, type ChatOptions } from '../gemini';
import { fakeGeminiApi, streamOf, transportTo, type Fake, type Scripted } from './fake_gemini_api';

const fakes: Fake[] = [];
afterEach(async () => {
  await Promise.all(fakes.splice(0).map((fake) => fake.close()));
});

async function fake(script: Scripted[]): Promise<Fake> {
  const made = await fakeGeminiApi(script);
  fakes.push(made);
  return made;
}

function options(more: Partial<ChatOptions> = {}): ChatOptions {
  return { system: 'sys', user: 'hi', model: 'gemini-3.8-flash', maxTokens: 100, sendsEffort: false, maxContinuations: behaviour.maxChatContinuations, ...more };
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

const overloaded: Scripted = { status: 503, body: '{"error":{"code":503,"message":"The model is overloaded.","status":"UNAVAILABLE"}}' };
const ok = (text = 'ok'): Scripted => ({ stream: streamOf({ text, usage: { prompt: 1, candidates: 1 } }) });
const cutOff = (text: string, prompt = 1): Scripted => ({ stream: streamOf({ text, finish: 'MAX_TOKENS', usage: { prompt, candidates: 100 } }) });

/** What the provider sends through the Google SDK for `params`, as a fake sees it. */
async function sentByProvider(params: Parameters<ReturnType<typeof chatProviderOf>['messages']['create']>[0]): Promise<{ path: string; body: unknown; key: unknown }> {
  const api = await fake([ok()]);
  await chatProviderOf({ provider: 'gemini', access: { apiKey: 'test-key', baseUrl: api.url } }).messages.create(params);
  return { path: api.seen[0].path, body: api.seen[0].body, key: api.seen[0].headers['x-goog-api-key'] };
}

describe('the request is the provider\'s, as the SDK sends it', () => {
  const base = { model: 'gemini-3.8-flash', max_tokens: 100, system: [{ type: 'text' as const, text: 'sys', cache_control: { type: 'ephemeral' as const } }], messages: [{ role: 'user' as const, content: 'hi' }] };

  test('a plain call on a Flash model writes the address, the key header and the body of the provider\'s', async () => {
    const expected = await sentByProvider(base);
    const api = await fake([ok()]);
    await chatDetailed(options(), transportTo(api.url));
    expect(api.seen[0].body).toEqual(expected.body);
    expect(api.seen[0].path).toBe(expected.path);
    expect(api.seen[0].path).toBe('/v1beta/models/gemini-3.8-flash:streamGenerateContent?alt=sse');
    expect(api.seen[0].headers['x-goog-api-key']).toBe(expected.key);
  });

  test('a Pro model is told nothing about thinking, as the provider leaves it', async () => {
    const model = 'gemini-3.1-pro-preview';
    const expected = await sentByProvider({ ...base, model });
    const api = await fake([ok()]);
    await chatDetailed(options({ model }), transportTo(api.url));
    expect(api.seen[0].body).toEqual(expected.body);
    expect(JSON.stringify(api.seen[0].body)).not.toContain('thinkingConfig');
  });

  test('every effort the provider maps is the module\'s, xhigh as the top level', async () => {
    for (const [effort, level] of [['low', 'LOW'], ['medium', 'MEDIUM'], ['high', 'HIGH'], ['xhigh', 'HIGH']] as const) {
      const expected = await sentByProvider({ ...base, thinking: { type: 'adaptive' }, output_config: { effort } });
      const api = await fake([ok()]);
      await chatDetailed(options({ effort, sendsEffort: true }), transportTo(api.url));
      expect(api.seen[0].body).toEqual(expected.body);
      expect(api.seen[0].body).toMatchObject({ generationConfig: { thinkingConfig: { thinkingLevel: level, includeThoughts: true } } });
    }
  });

  test('an effort asked of a model the platform sends none to is not sent', async () => {
    const api = await fake([ok()]);
    await chatDetailed(options({ effort: 'high', sendsEffort: false }), transportTo(api.url));
    expect(api.seen[0].body).toMatchObject({ generationConfig: { thinkingConfig: { thinkingBudget: 0 } } });
  });

  test('an empty system is left out', async () => {
    const expected = await sentByProvider({ ...base, system: undefined });
    const api = await fake([ok()]);
    await chatDetailed(options({ system: '' }), transportTo(api.url));
    expect(api.seen[0].body).toEqual(expected.body);
    expect(api.seen[0].body).not.toHaveProperty('systemInstruction');
  });

  test('a continuation turn writes the provider\'s request for the same conversation', async () => {
    const expected = await sentByProvider({
      ...base,
      messages: [
        { role: 'user', content: 'hi' },
        { role: 'assistant', content: 'part one' },
        { role: 'user', content: 'Continue exactly where you left off.' },
      ],
    });
    const api = await fake([cutOff('part one'), ok()]);
    await chatDetailed(options(), transportTo(api.url));
    expect(api.seen[1].body).toEqual(expected.body);
  });

  test('a structured call writes the request the provider writes for one forced tool', async () => {
    const schema = { type: 'object', properties: { greeting: { type: 'string' } } };
    const expected = await sentByProvider({
      model: 'gemini-3.8-flash',
      max_tokens: 100,
      system: [{ type: 'text', text: 'sys' }],
      messages: [{ role: 'user', content: 'hi' }],
      tools: [{ name: 'answer', description: 'The answer.', input_schema: { type: 'object', properties: { greeting: { type: 'string' } } } }],
      tool_choice: { type: 'tool', name: 'answer' },
    });
    const api = await fake([{ stream: streamOf({ calls: [{ name: 'answer', args: { greeting: 'hello' } }] }) }]);
    await chatStructured({ ...options(), structured: { name: 'answer', description: 'The answer.', schema } }, transportTo(api.url));
    expect(api.seen[0].body).toEqual(expected.body);
  });

  test('the key is in the header and in no address', async () => {
    const api = await fake([ok()]);
    await chatDetailed(options(), transportTo(api.url, { apiKey: 'AIza-made-up-key-0123456789' }));
    expect(api.seen[0].headers['x-goog-api-key']).toBe('AIza-made-up-key-0123456789');
    expect(api.seen[0].path).not.toContain('AIza');
    expect(api.seen[0].path).not.toContain('key=');
  });

  test('a base URL with trailing slashes and a model name with its models/ prefix address as the SDK does', async () => {
    const api = await fake([ok()]);
    await chatDetailed(options({ model: 'models/gemini-3.8-flash' }), transportTo(`${api.url}//`));
    expect(api.seen[0].path).toBe('/v1beta/models/gemini-3.8-flash:streamGenerateContent?alt=sse');
  });
});

describe('the reply is read as the provider reads it', () => {
  const chunksOf = (stream: string): Parameters<typeof toAnthropicMessage>[0][number][] =>
    stream
      .split('\r\n\r\n')
      .filter((line) => line !== '')
      .map((line) => JSON.parse(line.replace(/^data: /, '')));

  const cases: Array<[string, Parameters<typeof streamOf>[0]]> = [
    ['text', { text: 'hello', usage: { prompt: 10, candidates: 4 } }],
    ['text with cached tokens', { text: 'hello', usage: { prompt: 10, candidates: 4, cached: 6 } }],
    ['text after a thought summary, whose tokens are billed as output', { thought: 'thinking it over', signature: 'sig', text: 'hello', usage: { prompt: 10, candidates: 4, thoughts: 30 } }],
    ['a cut off reply', { text: 'hel', finish: 'MAX_TOKENS', usage: { prompt: 10, candidates: 100 } }],
  ];
  for (const [name, chunks] of cases) {
    test(name, async () => {
      const stream = streamOf(chunks);
      const message = toAnthropicMessage(chunksOf(stream), 'gemini-3.8-flash');
      const api = await fake([{ stream }]);
      const reply = await chatDetailed(options({ maxContinuations: 0 }), transportTo(api.url));
      expect(reply.text).toBe(message.content.flatMap((block) => (block.type === 'text' ? [block.text] : [])).join(''));
      expect(reply.truncated).toBe(message.stop_reason === 'max_tokens');
      expect(reply.usage).toEqual({
        inputTokens: message.usage.input_tokens,
        outputTokens: message.usage.output_tokens,
        cacheReadTokens: message.usage.cache_read_input_tokens ?? 0,
        cacheCreationTokens: message.usage.cache_creation_input_tokens ?? 0,
      });
    });
  }

  test('a reply in fragments is joined, a thought summary is not part of the text', async () => {
    const first = JSON.stringify({ candidates: [{ content: { role: 'model', parts: [{ thought: true, text: 'hmm' }, { text: 'hel' }] } }] });
    const second = JSON.stringify({ candidates: [{ content: { role: 'model', parts: [{ text: 'lo' }] }, finishReason: 'STOP' }], usageMetadata: { promptTokenCount: 3, candidatesTokenCount: 2 } });
    const stream = `data: ${first}\n\ndata: ${second}\n\n`;
    const message = toAnthropicMessage(chunksOf(stream.replace(/\n\n/g, '\r\n\r\n')), 'm');
    const api = await fake([{ stream }]);
    const reply = await chatDetailed(options(), transportTo(api.url));
    expect(reply.text).toBe('hello');
    expect(message.content.filter((block) => block.type === 'text')).toEqual([expect.objectContaining({ text: 'hello' })]);
  });

  test('every ending the provider raises on, the module fails on too, and without a second request', async () => {
    const endings = ['FINISH_REASON_UNSPECIFIED', 'SAFETY', 'RECITATION', 'LANGUAGE', 'OTHER', 'BLOCKLIST', 'PROHIBITED_CONTENT', 'SPII', 'MALFORMED_FUNCTION_CALL', 'IMAGE_SAFETY', 'UNEXPECTED_TOOL_CALL', 'TOO_MANY_TOOL_CALLS', 'IMAGE_PROHIBITED_CONTENT', 'NO_IMAGE', 'IMAGE_RECITATION', 'IMAGE_OTHER'];
    for (const finish of endings) {
      const stream = streamOf({ text: 'x', finish, finishMessage: 'because' });
      expect(() => toAnthropicMessage(chunksOf(stream), 'm')).toThrow(finish);
      const api = await fake([{ stream }]);
      expect(await failure(chatDetailed(options(), transportTo(api.url)))).toBe(`the model stopped with ${finish} (because), which is not an answer this call can use`);
      expect(api.seen.length).toBe(1);
    }
  });

  test('a finish reason it does not know is refused', async () => {
    const api = await fake([{ stream: streamOf({ text: 'x', finish: 'SOMETHING_NEW' }) }]);
    expect(await failure(chatDetailed(options(), transportTo(api.url)))).toBe('the model stopped with a reason this module does not know');
  });

  test('a refused prompt fails with its reason, and is not retried', async () => {
    const stream = streamOf({ blockReason: 'PROHIBITED_CONTENT', finish: null });
    expect(() => toAnthropicMessage(chunksOf(stream), 'm')).toThrow('refused the prompt (PROHIBITED_CONTENT)');
    const api = await fake([{ stream }]);
    expect(await failure(chatDetailed(options(), transportTo(api.url)))).toBe('the model refused the prompt (PROHIBITED_CONTENT)');
    expect(api.seen.length).toBe(1);
  });

  test('a part this module does not carry fails with the names of its fields', async () => {
    const stream = streamOf({ otherParts: [{ inlineData: { mimeType: 'image/png', data: 'AAAA' } }] });
    expect(() => toAnthropicMessage(chunksOf(stream), 'm')).toThrow('a part this translation does not carry (fields: inlineData)');
    const api = await fake([{ stream }]);
    expect(await failure(chatDetailed(options(), transportTo(api.url)))).toBe('the model replied with a part this module does not carry (fields: inlineData)');
  });

  test('a stream with no finish reason is a cut stream: retried, then failed with a fixed text', async () => {
    const cut: Scripted = { stream: streamOf({ text: 'half a reply', finish: null }) };
    expect(() => toAnthropicMessage(chunksOf(cut.stream), 'm')).toThrow('ended without a finish reason');
    const sleeps: number[] = [];
    const api = await fake([cut, ok()]);
    expect((await chatDetailed(options(), transportTo(api.url, { sleeps }))).text).toBe('ok');
    expect([api.seen.length, sleeps]).toEqual([2, [behaviour.retry.initialDelayMs]]);
    const always = await fake([cut]);
    expect(await failure(chatDetailed(options(), transportTo(always.url)))).toBe("the model stream ended before the reply's stop reason");
    expect(always.seen.length).toBe(behaviour.retry.attempts);
  });

  test('a stream with no events at all is retried', async () => {
    const api = await fake([{ stream: '' }, ok()]);
    expect((await chatDetailed(options(), transportTo(api.url))).text).toBe('ok');
    expect(api.seen.length).toBe(2);
  });

  test('a reply with no usage counts none, as the provider does', async () => {
    const stream = streamOf({ text: 'x', usage: null });
    expect(toAnthropicMessage(chunksOf(stream), 'm').usage.input_tokens).toBe(0);
    const api = await fake([{ stream }]);
    const reply = await chatDetailed(options(), transportTo(api.url));
    expect(reply.usage).toEqual({ inputTokens: 0, outputTokens: 0, cacheReadTokens: 0, cacheCreationTokens: 0 });
  });

  test('a reply with no answer and no usage is the retried "no answer" failure, not an empty reply', async () => {
    const empty: Scripted = { stream: streamOf({ text: '', usage: null }) };
    const api = await fake([empty, ok()]);
    expect((await chatDetailed(options(), transportTo(api.url))).text).toBe('ok');
    expect(api.seen.length).toBe(2);
    const always = await fake([empty]);
    expect(await failure(chatDetailed(options(), transportTo(always.url)))).toBe('the model stream carried no answer and no usage');
  });

  test('a reply holding a function call is a tool use whatever it finished on, as the provider takes it', async () => {
    for (const finish of ['STOP', 'MAX_TOKENS', null]) {
      const stream = streamOf({ calls: [{ name: 'answer', args: { greeting: 'hello' } }], finish });
      expect(toAnthropicMessage(chunksOf(stream), 'm').stop_reason).toBe('tool_use');
      const api = await fake([{ stream }]);
      const reply = await chatStructured({ ...options(), structured: { name: 'answer', description: 'd', schema: { type: 'object' } } }, transportTo(api.url));
      expect(reply.data).toEqual({ greeting: 'hello' });
    }
  });
});

describe('the repository\'s own fake Gemini answers the module', () => {
  test('a text answer and a forced call, with the usage the fake gives', async () => {
    const vendor = await fakeGemini();
    try {
      const reply = await chatDetailed(options(), transportTo(vendor.url));
      expect([reply.text, reply.usage.inputTokens, reply.usage.outputTokens]).toEqual([FAKE_TEXT, 10, 4]);
      const structured = await chatStructured({ ...options(), structured: { name: 'answer', description: 'd', schema: { type: 'object' } } }, transportTo(vendor.url));
      expect(structured.data).toEqual({ greeting: 'hello' });
      expect(vendor.received.map((one) => one.path)).toEqual(['/v1beta/models/gemini-3.8-flash:streamGenerateContent?alt=sse', '/v1beta/models/gemini-3.8-flash:streamGenerateContent?alt=sse']);
      expect(vendor.received[0].headers['x-goog-api-key']).toBe('test-key');
    } finally {
      await vendor.close();
    }
  });
});

test('a reply cut at the ceiling is continued where it stopped, each turn asked with the same ceiling', async () => {
  const api = await fake([cutOff('{"a":', 10), { stream: streamOf({ text: '1}', usage: { prompt: 30, candidates: 2 } }) }]);
  const reply = await chatDetailed(options(), transportTo(api.url));
  expect([reply.text, reply.continuations, reply.truncated]).toEqual(['{"a":1}', 1, false]);
  expect(reply.usage.inputTokens).toBe(40);
  expect(api.seen[1].body).toMatchObject({
    generationConfig: { maxOutputTokens: 100 },
    contents: [
      { role: 'user', parts: [{ text: 'hi' }] },
      { role: 'model', parts: [{ text: '{"a":' }] },
      { role: 'user', parts: [{ text: 'Continue exactly where you left off.' }] },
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

describe('a reply cut off before any text', () => {
  test('is not continued', async () => {
    const api = await fake([cutOff('')]);
    const reply = await chatDetailed(options(), transportTo(api.url));
    expect([reply.text, reply.truncated, reply.continuations, api.seen.length]).toEqual(['', true, 0, 1]);
  });

  const thoughtOnly: Scripted = { stream: streamOf({ thought: 'still thinking', finish: 'MAX_TOKENS', usage: { prompt: 5, candidates: 0, thoughts: 100 } }) };

  test('that went wholly on thinking is asked again one effort lower, once, and says so', async () => {
    const api = await fake([thoughtOnly, ok('answer')]);
    const reply = await chatDetailed(options({ effort: 'high', sendsEffort: true }), transportTo(api.url));
    expect([reply.text, reply.continuations, reply.truncated, reply.steppedDown]).toEqual(['answer', 0, false, { from: 'high', to: 'medium' }]);
    expect(api.seen.map((one) => JSON.stringify(one.body))).toEqual([expect.stringContaining('"thinkingLevel":"HIGH"'), expect.stringContaining('"thinkingLevel":"MEDIUM"')]);
    expect(reply.usage.outputTokens).toBe(101);
  });

  test('is stepped down once only, then left truncated', async () => {
    const api = await fake([thoughtOnly]);
    const reply = await chatDetailed(options({ effort: 'xhigh', sendsEffort: true }), transportTo(api.url));
    expect([reply.text, reply.truncated, reply.steppedDown, api.seen.length]).toEqual(['', true, { from: 'xhigh', to: 'high' }, 2]);
  });

  test('is not stepped down from the lowest effort, nor when none was asked', async () => {
    const lowest = await fake([thoughtOnly]);
    expect((await chatDetailed(options({ effort: 'low', sendsEffort: true }), transportTo(lowest.url))).steppedDown).toBeUndefined();
    expect(lowest.seen.length).toBe(1);
    const unasked = await fake([thoughtOnly]);
    expect((await chatDetailed(options(), transportTo(unasked.url))).steppedDown).toBeUndefined();
    expect(unasked.seen.length).toBe(1);
  });

  test('that carries no thought is not stepped down', async () => {
    const api = await fake([cutOff('')]);
    await chatDetailed(options({ effort: 'high', sendsEffort: true }), transportTo(api.url));
    expect(api.seen.length).toBe(1);
  });
});

describe('a structured answer', () => {
  const structured = { name: 'answer', description: 'd', schema: { type: 'object' } };
  const ask = (script: Scripted[]) => fake(script).then((api) => ({ api, run: () => chatStructured({ ...options(), structured }, transportTo(api.url)) }));

  test('a reply severed at the ceiling with no function call is refused, never read', async () => {
    const { run } = await ask([{ stream: streamOf({ text: '{"a":', finish: 'MAX_TOKENS' }) }]);
    expect(await failure(run())).toContain('truncated at the output ceiling');
  });

  test('a reply that calls no function is refused, saying what it did say', async () => {
    const { run } = await ask([{ stream: streamOf({ text: 'in prose' }) }]);
    expect(await failure(run())).toBe('the model did not call the "answer" function (finish: end_turn, content blocks: text)');
  });

  test('a call to another function is refused', async () => {
    const { run } = await ask([{ stream: streamOf({ calls: [{ name: 'other', args: {} }] }) }]);
    expect(await failure(run())).toBe('the model did not call the "answer" function (finish: tool_use, content blocks: tool_use)');
  });

  test('arguments that are not a JSON object are refused', async () => {
    for (const bad of ['text', [1, 2], 3]) {
      const { run } = await ask([{ stream: streamOf({ calls: [{ name: 'answer', args: bad }] }) }]);
      expect(await failure(run())).toBe('the model\'s "answer" function call carries arguments that are not a JSON object');
    }
  });

  test('a call with no arguments is an empty object', async () => {
    const { run } = await ask([{ stream: streamOf({ calls: [{ name: 'answer' }] }) }]);
    expect((await run()).data).toEqual({});
  });

  test('a recursive schema is refused before any request, as the provider refuses it, and a merely reused one is not', async () => {
    const recursive = { type: 'object', properties: { next: { $ref: '#/$defs/node' } }, $defs: { node: { type: 'object', properties: { next: { $ref: '#/$defs/node' } } } } };
    const mutual = { type: 'object', $defs: { a: { properties: { b: { $ref: '#/$defs/b' } } }, b: { properties: { a: { $ref: '#/$defs/a' } } } } };
    const reused = { type: 'object', properties: { x: { $ref: '#/$defs/leaf' }, y: { $ref: '#/$defs/leaf' } }, $defs: { leaf: { type: 'string' } } };
    for (const schema of [recursive, mutual]) {
      expect(() => assertSchemaIsNotRecursive(schema, 'answer')).toThrow('is recursive');
      const api = await fake([{ stream: streamOf({ calls: [{ name: 'answer', args: {} }] }) }]);
      expect(await failure(chatStructured({ ...options(), structured: { ...structured, schema } }, transportTo(api.url)))).toContain('is recursive');
      expect(api.seen.length).toBe(0);
    }
    expect(() => assertSchemaIsNotRecursive(reused, 'answer')).not.toThrow();
    const api = await fake([{ stream: streamOf({ calls: [{ name: 'answer', args: { x: 'a' } }] }) }]);
    expect((await chatStructured({ ...options(), structured: { ...structured, schema: reused } }, transportTo(api.url))).data).toEqual({ x: 'a' });
  });
});

test('a server error is retried, and a bad key or a bad request is not', async () => {
  const sleeps: number[] = [];
  const api = await fake([overloaded, ok()]);
  expect((await chatDetailed(options(), transportTo(api.url, { sleeps }))).text).toBe('ok');
  expect(api.seen.length).toBe(2);
  expect(sleeps).toEqual([behaviour.retry.initialDelayMs]);

  for (const status of [400, 404]) {
    const refusing = await fake([{ status, body: `{"error":{"code":${status},"message":"nope","status":"INVALID_ARGUMENT"}}` }]);
    expect(await failure(chatDetailed(options(), transportTo(refusing.url)))).toBe(`${status} nope`);
    expect(refusing.seen.length).toBe(1);
  }
  for (const status of [401, 403]) {
    const refusing = await fake([{ status, body: `{"error":{"code":${status},"message":"nope","status":"PERMISSION_DENIED"}}` }]);
    expect(await failure(chatDetailed(options(), transportTo(refusing.url)))).toBe(`the Gemini API answered ${status} to the api_key setting: check that it is a current Gemini API key that may use this model`);
    expect(refusing.seen.length).toBe(1);
  }
  // The same answer as an event in the stream.
  const inStream = await fake([{ stream: 'data: {"error":{"code":403,"message":"nope","status":"PERMISSION_DENIED"}}\r\n\r\n' }]);
  expect(await failure(chatDetailed(options(), transportTo(inStream.url)))).toBe('the Gemini API answered 403 to the api_key setting: check that it is a current Gemini API key that may use this model');
});

test('a failing request is tried behaviour.json\'s attempts, waiting its growing delays', async () => {
  const sleeps: number[] = [];
  const api = await fake([overloaded]);
  expect(await failure(chatDetailed(options(), transportTo(api.url, { sleeps })))).toBe('503 The model is overloaded.');
  const { attempts, initialDelayMs, multiple } = behaviour.retry;
  expect(api.seen.length).toBe(attempts);
  expect(sleeps).toEqual(Array.from({ length: attempts - 1 }, (_, at) => initialDelayMs * multiple ** at));
});

test('a 429 waits the provider\'s Retry-After, and one naming no wait waits rateLimitWaitMs', async () => {
  const limited = (headers: Record<string, string> = {}): Scripted => ({ status: 429, body: '{"error":{"code":429,"message":"slow down","status":"RESOURCE_EXHAUSTED"}}', headers });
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
  const api = await fake([{ stream: streamOf({ text: 'late', usage: { prompt: 1, candidates: 1 } }), hold: released }, ok()]);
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

test('an error the vendor sends in place of a chunk is its status: retried for a server failure, not for a bad request', async () => {
  const event = (code: number) => `data: {"error":{"code":${code},"message":"stream ${code}","status":"X"}}\n\n`;
  const api = await fake([{ stream: event(503) }, ok()]);
  expect((await chatDetailed(options(), transportTo(api.url))).text).toBe('ok');
  const refusing = await fake([{ stream: event(400) }]);
  expect(await failure(chatDetailed(options(), transportTo(refusing.url)))).toBe('400 stream 400');
  expect(refusing.seen.length).toBe(1);
  const whole = await fake([{ status: 200, body: '{"error":{"code":400,"message":"whole body","status":"X"}}' }]);
  expect(await failure(chatDetailed(options(), transportTo(whole.url)))).toBe('400 whole body');
});

test('a stream cut in the second turn of a continued reply keeps the first turn and retries only the cut one', async () => {
  const api = await fake([cutOff('{"a":', 10), { stream: streamOf({ text: '1', finish: null }) }, { stream: streamOf({ text: '1}', usage: { prompt: 30, candidates: 2 } }) }]);
  const reply = await chatDetailed(options(), transportTo(api.url));
  expect([reply.text, reply.continuations, reply.truncated]).toEqual(['{"a":1}', 1, false]);
  expect(api.seen.length).toBe(3);
  expect(api.seen[2].body).toEqual(api.seen[1].body);
});

test('an endpoint that answers JSON rather than a stream is read, as one chunk or as an array of them', async () => {
  const chunk = { candidates: [{ content: { role: 'model', parts: [{ text: 'whole' }] }, finishReason: 'STOP' }], usageMetadata: { promptTokenCount: 4, candidatesTokenCount: 2 } };
  for (const body of [JSON.stringify(chunk), JSON.stringify([chunk])]) {
    const api = await fake([{ status: 200, body }]);
    const reply = await chatDetailed(options(), transportTo(api.url));
    expect([reply.text, reply.usage.inputTokens, reply.usage.outputTokens]).toEqual(['whole', 4, 2]);
  }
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
  expect(await failure(chatDetailed(options(), transport))).toBe('the host ended the call this request was made for (the Gemini API)');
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
  expect(await failure(chatDetailed(options(), transport))).toBe('the host did not let this module reach 127.0.0.1:9 (the Gemini API)');
  expect([asked, sleeps]).toEqual([1, []]);
});

describe('a reply that carries an answer but no token counts', () => {
  const zero = { inputTokens: 0, outputTokens: 0, cacheReadTokens: 0, cacheCreationTokens: 0 };

  test('keeps its answer and counts zero, without asking again', async () => {
    const api = await fake([{ stream: streamOf({ text: 'the answer', usage: null }) }, ok('a second, paid answer')]);
    const reply = await chatDetailed(options(), transportTo(api.url));
    expect([reply.text, reply.usage, api.seen.length]).toEqual(['the answer', zero, 1]);
  });

  test('a later chunk whose usage metadata has no counts does not overwrite the counts an earlier chunk gave', async () => {
    const stream = `${streamOf({ text: 'the answer', usage: { prompt: 10, candidates: 4 } })}data: {"usageMetadata":{}}\r\n\r\n`;
    const api = await fake([{ stream }]);
    const reply = await chatDetailed(options(), transportTo(api.url));
    expect([reply.text, reply.usage.inputTokens, reply.usage.outputTokens]).toEqual(['the answer', 10, 4]);
  });
});

test('includeThoughts is sent only with a thinking level, and a thinking level only when thinking is on (an effort to a model the platform sends one to)', async () => {
  for (const model of ['gemini-3.8-flash', 'gemini-3.1-pro-preview']) {
    for (const sendsEffort of [true, false]) {
      for (const effort of [undefined, 'low', 'xhigh'] as const) {
        const api = await fake([ok()]);
        await chatDetailed(options({ model, sendsEffort, ...(effort !== undefined ? { effort } : {}) }), transportTo(api.url));
        const body = api.seen[0].body;
        const config = typeof body === 'object' && body !== null ? Reflect.get(Reflect.get(body, 'generationConfig'), 'thinkingConfig') : undefined;
        const thinking = effort !== undefined && sendsEffort;
        expect(config !== undefined && Reflect.has(config, 'thinkingLevel')).toBe(thinking);
        expect(config !== undefined && Reflect.has(config, 'includeThoughts')).toBe(thinking);
      }
    }
  }
});
