// The client against a fake Messages API: scripted answers and what each
// must produce. The retries' delays come from packages/anthropic/behaviour.json.

import { HOST_CALL_ENDED, HOST_CALL_PAST_DEADLINE } from '@listen-fire/module-kit/retry_fetch';

import behaviour from '../behaviour.json';
import { BEHAVIOUR_BACKOFF, ChatFailure, chatDetailed, vendorWaitMs, type ChatOptions, type ChatReply, type Effort } from '../anthropic';
import { fakeAnthropic, streamOf, transportTo, type Fake, type Scripted } from './fake_messages_api';

const fakes: Fake[] = [];
afterEach(async () => {
  await Promise.all(fakes.splice(0).map((fake) => fake.close()));
});

async function fake(script: Scripted[]): Promise<Fake> {
  const made = await fakeAnthropic(script);
  fakes.push(made);
  return made;
}

function options(more: Partial<ChatOptions> = {}): ChatOptions {
  return { system: 'sys', user: 'hi', model: 'claude-sonnet-5', maxTokens: 100, maxContinuations: behaviour.maxChatContinuations, ...more };
}

async function failure(asked: Promise<ChatReply>): Promise<string> {
  try {
    await asked;
  } catch (error) {
    if (error instanceof ChatFailure) return error.message;
    throw error;
  }
  throw new Error('the call answered');
}

const overloaded: Scripted = { status: 529, body: '{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}' };
const ok = (text = 'ok'): Scripted => ({ stream: streamOf([['text', text]], 'end_turn', { input: 1, output: 1 }) });

test('a streamed reply is reassembled and sent on the key', async () => {
  const api = await fake([{ stream: streamOf([['text', '{"a":'], ['text', '1}']], 'end_turn', { input: 10, output: 8 }) }]);
  const reply = await chatDetailed(options(), transportTo(api.url));
  expect(reply.text).toBe('{"a":1}');
  expect(reply.usage).toEqual({ inputTokens: 10, outputTokens: 8, cacheReadTokens: 0, cacheCreationTokens: 0 });
  expect(reply.truncated).toBe(false);
  const [{ body, headers }] = api.seen;
  expect(headers['x-api-key']).toBe('test-key');
  expect(headers['anthropic-version']).toBe('2023-06-01');
  expect(body).toMatchObject({ stream: true, system: [{ cache_control: { type: 'ephemeral' } }], messages: [{ role: 'user', content: 'hi' }] });
  expect(body).not.toHaveProperty('thinking');
});

test('a reply cut at the ceiling is continued where it stopped', async () => {
  const api = await fake([
    { stream: streamOf([['text', '{"a":']], 'max_tokens', { input: 10, output: 100 }) },
    { stream: streamOf([['text', '1}']], 'end_turn', { input: 30, output: 2 }) },
  ]);
  const reply = await chatDetailed(options(), transportTo(api.url));
  expect([reply.text, reply.continuations, reply.truncated]).toEqual(['{"a":1}', 1, false]);
  expect(reply.usage.inputTokens).toBe(40);
  expect(api.seen[1].body).toMatchObject({
    messages: [
      { role: 'user', content: 'hi' },
      { role: 'assistant', content: '{"a":' },
      { role: 'user', content: 'Continue exactly where you left off.' },
    ],
  });
});

test('a reply still cut off after maxContinuations is truncated, with the continuations made', async () => {
  const cut: Scripted = { stream: streamOf([['text', 'more']], 'max_tokens', { input: 1, output: 100 }) };
  const api = await fake([cut]);
  const reply = await chatDetailed(options(), transportTo(api.url));
  expect([reply.truncated, reply.continuations, api.seen.length]).toEqual([true, behaviour.maxChatContinuations, behaviour.maxChatContinuations + 1]);
  const none = await fake([cut]);
  const once = await chatDetailed(options({ maxContinuations: 0 }), transportTo(none.url));
  expect([once.truncated, once.continuations, none.seen.length]).toEqual([true, 0, 1]);
});

test('a reply that only thought is asked again one effort lower', async () => {
  const api = await fake([
    { stream: streamOf([['thinking', 'hmm']], 'max_tokens', { input: 10, output: 100 }) },
    { stream: streamOf([['text', 'ok']], 'end_turn', { input: 10, output: 3 }) },
  ]);
  const reply = await chatDetailed(options({ effort: 'high' }), transportTo(api.url));
  expect(reply.steppedDown).toEqual({ from: 'high', to: 'medium' });
  expect([reply.text, reply.continuations, reply.effort]).toEqual(['ok', 0, 'medium']);
  expect(api.seen[0].body).toMatchObject({ thinking: { type: 'adaptive' }, output_config: { effort: 'high' } });
  expect(api.seen[1].body).toMatchObject({ output_config: { effort: 'medium' } });
});

test('effort is stepped down once, and not at all with no effort or at the lowest', async () => {
  const thought: Scripted = { stream: streamOf([['thinking', 'hmm']], 'max_tokens', { input: 1, output: 100 }) };
  const twice = await fake([thought]);
  const reply = await chatDetailed(options({ effort: 'xhigh' }), transportTo(twice.url));
  expect([reply.truncated, reply.steppedDown, twice.seen.length]).toEqual([true, { from: 'xhigh', to: 'high' }, 2]);
  const unsteppable: Array<Effort | undefined> = [undefined, 'low'];
  for (const effort of unsteppable) {
    const api = await fake([thought]);
    const plain = await chatDetailed(options(effort === undefined ? {} : { effort }), transportTo(api.url));
    expect([plain.truncated, plain.steppedDown, api.seen.length]).toEqual([true, undefined, 1]);
  }
});

test('a model that does not think adaptively is sent no effort', async () => {
  const api = await fake([ok()]);
  await chatDetailed(options({ model: 'claude-haiku-4-5', effort: 'high' }), transportTo(api.url));
  expect(api.seen[0].body).not.toHaveProperty('thinking');
  expect(api.seen[0].body).not.toHaveProperty('output_config');
});

test('blocks are sent as the user turn with their cache marks, and an empty system is left out', async () => {
  const api = await fake([ok()]);
  await chatDetailed(options({ system: '', user: [{ text: 'a', cacheBreakpoint: true }, { text: 'b' }] }), transportTo(api.url));
  expect(api.seen[0].body).not.toHaveProperty('system');
  expect(api.seen[0].body).toMatchObject({
    messages: [{ role: 'user', content: [{ type: 'text', text: 'a', cache_control: { type: 'ephemeral' } }, { type: 'text', text: 'b' }] }],
  });
  expect(JSON.stringify(api.seen[0].body)).not.toContain('"text":"b","cache_control"');
});

test('a server error is retried and a bad key is not', async () => {
  const sleeps: number[] = [];
  const api = await fake([overloaded, ok()]);
  expect((await chatDetailed(options(), transportTo(api.url, { sleeps }))).text).toBe('ok');
  expect(api.seen.length).toBe(2);
  expect(sleeps).toEqual([behaviour.retry.initialDelayMs]);

  const refusing = await fake([{ status: 401, body: '{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}' }]);
  expect(await failure(chatDetailed(options(), transportTo(refusing.url)))).toBe('the Anthropic API answered 401 to the api_key setting: check that it is a current Anthropic API key that may use this model');
  expect(refusing.seen.length).toBe(1);
});

test('a failing request is tried behaviour.json\'s attempts, waiting its growing delays', async () => {
  const sleeps: number[] = [];
  const api = await fake([overloaded]);
  expect(await failure(chatDetailed(options(), transportTo(api.url, { sleeps })))).toBe('529 overloaded_error: Overloaded');
  const { attempts, initialDelayMs, multiple } = behaviour.retry;
  expect(api.seen.length).toBe(attempts);
  expect(sleeps).toEqual(Array.from({ length: attempts - 1 }, (_, at) => initialDelayMs * multiple ** at));
});

test('a 429 waits the provider\'s Retry-After, and one naming no wait waits rateLimitWaitMs', async () => {
  const limited = (headers: Record<string, string> = {}): Scripted => ({ status: 429, body: '{"type":"error","error":{"type":"rate_limit_error","message":"slow down"}}', headers });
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
  expect(await failure(chatDetailed(options(), transportTo(always.url, { sleeps: alwaysSleeps })))).toBe('429 rate_limit_error: slow down');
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
  const api = await fake([{ stream: streamOf([['text', 'late']], 'end_turn', { input: 1, output: 1 }), hold: released }, ok()]);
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

test('an error event in the stream is retried when the provider is overloaded, and not otherwise', async () => {
  const event = (kind: string) => `event: message_start\ndata: {"type":"message_start","message":{"usage":{"input_tokens":1}}}\n\nevent: error\ndata: {"type":"error","error":{"type":"${kind}","message":"stream ${kind}"}}\n\n`;
  const api = await fake([{ stream: event('overloaded_error') }, ok()]);
  expect((await chatDetailed(options(), transportTo(api.url))).text).toBe('ok');
  const refusing = await fake([{ stream: event('invalid_request_error') }]);
  expect(await failure(chatDetailed(options(), transportTo(refusing.url)))).toBe('stream invalid_request_error');
  expect(refusing.seen.length).toBe(1);
});

test('a 401 or 403 that arrives as an error event inside the stream gives the text a 401 or 403 status gives', async () => {
  const event = (kind: string) => `event: message_start\ndata: {"type":"message_start","message":{"usage":{"input_tokens":1}}}\n\nevent: error\ndata: {"type":"error","error":{"type":"${kind}","message":"invalid x-api-key sk-ant-echoed"}}\n\n`;
  for (const [kind, status] of [['authentication_error', 401], ['permission_error', 403]] as const) {
    const refusing = await fake([{ stream: event(kind) }]);
    expect(await failure(chatDetailed(options(), transportTo(refusing.url)))).toBe(`the Anthropic API answered ${status} to the api_key setting: check that it is a current Anthropic API key that may use this model`);
    expect(refusing.seen.length).toBe(1);
  }
});

test('a stream that ends before its stop reason is a connection error: retried, then failed with a fixed text', async () => {
  const whole = streamOf([['text', 'half a reply']], 'end_turn', { input: 1, output: 1 });
  const cut: Scripted = { stream: whole.slice(0, whole.indexOf('event: message_delta')) };
  const sleeps: number[] = [];
  const api = await fake([cut, ok()]);
  expect((await chatDetailed(options(), transportTo(api.url, { sleeps }))).text).toBe('ok');
  expect([api.seen.length, sleeps]).toEqual([2, [behaviour.retry.initialDelayMs]]);

  const always = await fake([cut]);
  expect(await failure(chatDetailed(options(), transportTo(always.url)))).toBe('the model stream ended before the reply\'s stop reason');
  expect(always.seen.length).toBe(behaviour.retry.attempts);
});

test('a stream whose stop reason is null, or that has no message_delta, is a cut stream', async () => {
  const whole = streamOf([['text', 'half a reply']], 'end_turn', { input: 1, output: 1 });
  const nullReason = whole.replace('"stop_reason":"end_turn"', '"stop_reason":null');
  expect(nullReason).not.toBe(whole);
  const noDelta = whole.slice(0, whole.indexOf('event: message_delta')) + whole.slice(whole.indexOf('event: message_stop'));
  for (const stream of [nullReason, noDelta]) {
    const cut: Scripted = { stream };
    const retried = await fake([cut, ok()]);
    expect((await chatDetailed(options(), transportTo(retried.url))).text).toBe('ok');
    expect(retried.seen.length).toBe(2);

    const always = await fake([cut]);
    expect(await failure(chatDetailed(options(), transportTo(always.url)))).toBe("the model stream ended before the reply's stop reason");
    expect(always.seen.length).toBe(behaviour.retry.attempts);
  }
});

test('a stream cut in the second turn of a continued reply keeps the first turn and retries only the cut one', async () => {
  const second = streamOf([['text', '1']], 'end_turn', { input: 1, output: 1 });
  const api = await fake([
    { stream: streamOf([['text', '{"a":']], 'max_tokens', { input: 10, output: 100 }) },
    { stream: second.slice(0, second.indexOf('event: message_delta')) },
    { stream: streamOf([['text', '1}']], 'end_turn', { input: 30, output: 2 }) },
  ]);
  const reply = await chatDetailed(options(), transportTo(api.url));
  expect([reply.text, reply.continuations, reply.truncated]).toEqual(['{"a":1}', 1, false]);
  expect(api.seen.length).toBe(3);
  expect(api.seen[2].body).toEqual(api.seen[1].body);
  expect(api.seen[2].body).toMatchObject({ messages: [{ role: 'user', content: 'hi' }, { role: 'assistant', content: '{"a":' }, { role: 'user', content: 'Continue exactly where you left off.' }] });
});

test('an endpoint that answers JSON rather than a stream is read', async () => {
  const body = JSON.stringify({ content: [{ type: 'text', text: 'whole' }], stop_reason: 'end_turn', usage: { input_tokens: 4, output_tokens: 2 } });
  const api = await fake([{ status: 200, body }]);
  const reply = await chatDetailed(options(), transportTo(api.url));
  expect([reply.text, reply.usage.inputTokens, reply.usage.outputTokens]).toEqual(['whole', 4, 2]);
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
  expect(await failure(chatDetailed(options(), transport))).toBe('the host did not let this module reach 127.0.0.1:9 (the Anthropic API)');
  expect([asked, sleeps]).toEqual([1, []]);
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
  expect(await failure(chatDetailed(options(), transport))).toBe('the host ended the call this request was made for (the Anthropic API)');
  expect([asked, sleeps]).toEqual([1, []]);
});

describe('a reply that carries an answer but no token counts', () => {
  const zero = { inputTokens: 0, outputTokens: 0, cacheReadTokens: 0, cacheCreationTokens: 0 };

  test('keeps its answer and counts zero, without asking again', async () => {
    const whole = streamOf([['text', 'the answer']], 'end_turn', { input: 10, output: 4 });
    const noCounts = whole.replace(/"usage":\{[^}]*\}/g, '"usage":{}');
    expect(noCounts).not.toBe(whole);
    const api = await fake([{ stream: noCounts }, ok('a second, paid answer')]);
    const reply = await chatDetailed(options(), transportTo(api.url));
    expect([reply.text, reply.usage, api.seen.length]).toEqual(['the answer', zero, 1]);
  });

  test('a later event whose usage has no counts does not overwrite the counts an earlier event gave', async () => {
    const whole = streamOf([['text', 'the answer']], 'end_turn', { input: 10, output: 4 });
    const emptied = whole.replace('"usage":{"output_tokens":4}', '"usage":{}');
    expect(emptied).not.toBe(whole);
    const api = await fake([{ stream: emptied }]);
    const reply = await chatDetailed(options(), transportTo(api.url));
    expect([reply.text, reply.usage.inputTokens, reply.usage.outputTokens]).toEqual(['the answer', 10, 0]);
  });
});
