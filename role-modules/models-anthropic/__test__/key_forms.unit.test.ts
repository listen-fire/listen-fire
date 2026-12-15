// What of the api_key setting can reach a text that comes back from a call:
// the same cases, with the vendor's wire shapes changed, in each models
// module. A 401 or 403 and a fetch that throws answer with a fixed text; every
// other failed answer keeps the vendor's own words with any run of 6 or more
// characters of the key taken out.

import { PROTOCOL_VERSION } from 'engine-contracts';
import { answerSlotRequest } from 'module-runtime/module_wire/slot_answer';

import { BEHAVIOUR_BACKOFF, withoutKey } from '../anthropic';
import { MANIFEST, modelsAnswer, type Reaching } from '../models';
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

async function ask(reaching: Reaching, settings: Record<string, unknown>): Promise<unknown> {
  const params = { label: 'extract', system: 'sys', userMessage: 'hi', model: 'claude-sonnet-5', maxTokens: 100, maxContinuations: 5 };
  const answered = await answerSlotRequest(MANIFEST, modelsAnswer(() => reaching), { protocolVersion: PROTOCOL_VERSION, method: 'models.call', params, settings });
  return answered.body;
}

const KEY = 'sk-ant-api03-Zq8vK2mXe7LpR4nT9wYb';

/** The key as a vendor repeats it: whole, masked in the middle (the first 6 and last 4 characters kept), or its first half. */
const FORMS: Array<[string, string]> = [
  ['the whole key', KEY],
  ['the key masked in the middle', `${KEY.slice(0, 6)}${'*'.repeat(KEY.length - 10)}${KEY.slice(-4)}`],
  ['the first half of the key', KEY.slice(0, KEY.length / 2)],
];

function expectNoRunOfTheKey(said: string): void {
  for (let at = 0; at + 6 <= KEY.length; at += 1) expect(said).not.toContain(KEY.slice(at, at + 6));
}

const json = (status: number, body: unknown): Scripted => ({ status, body: JSON.stringify(body), contentType: 'application/json' });
const failing = (status: number, kind: string, message: string): Scripted => json(status, { type: 'error', error: { type: kind, message } });

describe('a failed status', () => {
  const kept: Array<[number, (echo: string) => Scripted]> = [
    [400, (echo) => failing(400, 'invalid_request_error', `model not found, saw ${echo}`)],
    [429, (echo) => failing(429, 'rate_limit_error', `slow down for ${echo}`)],
    [500, (echo) => failing(500, 'api_error', `upstream failed for ${echo}`)],
  ];
  for (const [status, script] of kept) {
    for (const [form, echo] of FORMS) {
      test(`${status} keeps the vendor's words and holds no run of the key (${form})`, async () => {
        const api = await fake([script(echo)]);
        const said = JSON.stringify(await ask(reachingTo(api.url), { api_key: KEY }));
        expect(said).toContain('"ok":false');
        expect(said).toMatch(new RegExp(`${status} (invalid_request_error|rate_limit_error|api_error): `));
        expectNoRunOfTheKey(said);
      });
    }
  }

  for (const status of [401, 403]) {
    for (const [form, echo] of FORMS) {
      test(`${status} answers a fixed text with nothing of the vendor's body (${form})`, async () => {
        const api = await fake([failing(status, 'authentication_error', `invalid x-api-key ${echo}`)]);
        const body = await ask(reachingTo(api.url), { api_key: KEY });
        expect(body).toMatchObject({ ok: false, error: { code: 'model_failed', message: `the Anthropic API answered ${status} to the api_key setting: check that it is a current Anthropic API key that may use this model` } });
        expect(api.seen.length).toBe(1);
        expectNoRunOfTheKey(JSON.stringify(body));
      });
    }
  }
});

describe('a failure that is not a status', () => {
  const streamed = (events: string): Scripted => ({ stream: events });
  const started = 'event: message_start\ndata: {"type":"message_start","message":{"usage":{"input_tokens":1}}}\n\n';
  const paths: Array<[string, (echo: string) => Scripted]> = [
    ['an error inside a stream', (echo) => streamed(`${started}event: error\ndata: {"type":"error","error":{"type":"invalid_request_error","message":"stream failed ${echo}"}}\n\n`)],
    ['a body that is not JSON', (echo) => ({ status: 200, body: `{"echo": "${echo}"`, contentType: 'application/json' })],
    ['a stream event that is not JSON', (echo) => streamed(`${started}event: content_block_delta\ndata: not json ${echo}\n\n`)],
    ['a stream cut before its stop reason', (echo) => streamed(`${started}event: content_block_start\ndata: {"type":"content_block_start","index":0,"content_block":{"type":"text","text":"${echo}"}}\n\n`)],
  ];
  for (const [path, script] of paths) {
    for (const [form, echo] of FORMS) {
      test(`${path} holds no run of the key (${form})`, async () => {
        const api = await fake([script(echo)]);
        const said = JSON.stringify(await ask(reachingTo(api.url), { api_key: KEY }));
        expect(said).toContain('"ok":false');
        expectNoRunOfTheKey(said);
      });
    }
  }

  const refused = (message: string) => Object.assign(new Error(message), { code: 'LF_POLICY_REFUSAL' });
  const throwing: Array<[string, (echo: string) => Partial<Reaching>, string]> = [
    ['a connection that could not be made', (echo) => ({ fetch: async () => { throw new Error(`connect ECONNREFUSED ${echo}`); } }), 'could not connect to the Anthropic API'],
    ['a connection cut while the answer was read', (echo) => ({ fetch: async () => ({ status: 200, headers: { get: () => null }, text: async () => { throw new Error(`socket hang up ${echo}`); } }) }), 'the connection to the Anthropic API was cut'],
    ['a request that hangs', () => ({ requestTimeoutMs: 20, fetch: () => new Promise(() => undefined) }), 'the request to the Anthropic API timed out'],
    ['a request the host refused', (echo) => ({ fetch: async () => { throw refused(`this module may not reach ${echo}`); } }), 'the host did not let this module reach 127.0.0.1:9 (the Anthropic API)'],
  ];
  for (const [path, more, text] of throwing) {
    for (const [form, echo] of FORMS) {
      test(`${path} answers a fixed text and holds no run of the key (${form})`, async () => {
        const body = await ask(reachingTo('http://127.0.0.1:9', more(echo)), { api_key: KEY });
        expect(body).toMatchObject({ ok: false, error: { code: 'model_failed', message: text } });
        expectNoRunOfTheKey(JSON.stringify(body));
      });
    }
  }
});

test('an answer that succeeds carries no run of the key in its cost or usage', async () => {
  const api = await fake([{ stream: streamOf([['text', 'ok']], 'end_turn', { input: 3, output: 2 }) }]);
  const said = JSON.stringify(await ask(reachingTo(api.url), { api_key: KEY }));
  expect(said).toContain('"ok":true');
  expectNoRunOfTheKey(said);
});

describe('withoutKey', () => {
  const key = 'sk-ant-api03-Zq8vK2mXe7LpR4nT9wYb';

  test('cuts a vendor message past 2,000 characters before it looks for the key, and says it was cut', () => {
    const long = `${'x'.repeat(3_000_000)}${key}`;
    const kept = withoutKey(long, key);
    expect(kept).toBe(`${'x'.repeat(2_000)}… (cut at 2,000 characters)`);
  });

  test('removes the whole key, its masked form, and its first half', () => {
    for (const [, echo] of FORMS) expect(withoutKey(`saw ${echo} here`, key)).not.toContain(echo.slice(0, 6));
    expect(withoutKey(`saw ${key} here`, key)).toBe('saw [the api_key setting] here');
  });

  test('keeps the shorter runs of the key that stay in a masked form', () => {
    const masked = `${key.slice(0, 6)}${'*'.repeat(20)}${key.slice(-4)}`;
    expect(withoutKey(masked, key)).toBe(`[the api_key setting]${'*'.repeat(20)}${key.slice(-4)}`);
  });

  test('leaves a text that shares no run of 6 characters with the key as it was', () => {
    expect(withoutKey('model not found, a context that is too long', key)).toBe('model not found, a context that is too long');
    expect(withoutKey('sk-an 1-ant', key)).toBe('sk-an 1-ant');
  });

  test('a key shorter than 6 characters is removed where it appears whole, and an empty key removes nothing', () => {
    expect(withoutKey('a key abc is here', 'abc')).toBe('a key [the api_key setting] is here');
    expect(withoutKey('nothing to remove', '')).toBe('nothing to remove');
  });
});
