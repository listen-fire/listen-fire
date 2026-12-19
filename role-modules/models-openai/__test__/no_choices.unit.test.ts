// A reply with no choices is the call's to answer as a reply it cannot read.

import behaviour from '../../../packages/anthropic/behaviour.json';
import { ChatFailure, chatDetailed, type ChatOptions } from '../openai';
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

const ok = (text = 'ok'): Scripted => ({ stream: streamOf({ text, finish: 'stop', usage: { prompt: 1, completion: 1 } }) });

describe('a reply with no choices', () => {
  const noChoices = (body: unknown): Scripted => ({ status: 200, body: JSON.stringify(body), contentType: 'application/json' });

  test('is a reply the call cannot read: asked again as a transient fault, then failed with a fixed text', async () => {
    for (const body of [{ id: 'x', usage: { prompt_tokens: 1, completion_tokens: 1 } }, { choices: [], usage: { prompt_tokens: 1, completion_tokens: 1 } }, { choices: null }]) {
      const sleeps: number[] = [];
      const retried = await fake([noChoices(body), ok()]);
      expect((await chatDetailed(options(), transportTo(retried.url, { sleeps }))).text).toBe('ok');
      expect([retried.seen.length, sleeps]).toEqual([2, [behaviour.retry.initialDelayMs]]);

      const always = await fake([noChoices(body)]);
      expect(await failure(chatDetailed(options(), transportTo(always.url)))).toBe('the model endpoint answered with no choices');
      expect(always.seen.length).toBe(behaviour.retry.attempts);
    }
  });
});
