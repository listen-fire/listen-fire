// The ocr role's answers, through the slot envelope rules the component
// answers by, against a fake Gemini API: the request a read sends (the file
// inline, the key in a header), the reply's text, pages and cost, each number
// setting's default and refusal, the model the install picks, the
// conformance cases of the ocr slot, and no part of the key in any failure.

import { HOST_CALL_ENDED, HOST_CALL_PAST_DEADLINE } from '@listen-fire/module-kit/retry_fetch';
import { PROTOCOL_VERSION } from 'engine-contracts';
import { OCR_METHODS, OcrPricesAnswer, OcrReadAnswer } from 'engine-contracts/slots';
import { SlotClient, commonSlotCases, ocrSlotCases, pngOf, scannedPdfOf, serveSlot, textImage, type ServedSlot } from 'module-runtime/module-wire';
import { answerSlotRequest } from 'module-runtime/module_wire/slot_answer';

import pricing from '../prices.json';
import { BEHAVIOUR_BACKOFF } from '../gemini_read';
import { DEFAULT_MAX_FILE_BYTES, DEFAULT_MAX_OUTPUT_TOKENS, DEFAULT_MODEL, DEFAULT_REQUEST_TIMEOUT_MS, MANIFEST, checkInstall, ocrAnswer, type Reaching } from '../ocr';
import { fakeGeminiApi, filePartOf, replyOf, type Fake, type Reply, type Scripted } from './fake_gemini_api';

const fakes: Fake[] = [];
afterEach(async () => {
  await Promise.all(fakes.splice(0).map((fake) => fake.close()));
});

async function fake(script: Scripted[]): Promise<Fake> {
  const made = await fakeGeminiApi(script);
  fakes.push(made);
  return made;
}

const reading = (reply: Reply = {}): Scripted => replyOf({ text: 'ACME ROBOTICS', ...reply });

function reachingTo(url: string, sleeps: number[] = []): Reaching {
  return { fetch: (to, init) => fetch(to, init), baseUrl: url, backoff: BEHAVIOUR_BACKOFF, sleep: async (ms) => void sleeps.push(ms), now: () => Date.now() };
}

async function ask(reaching: Reaching, method: string, params: Record<string, unknown>, settings: Record<string, unknown> = { api_key: 'test-key' }) {
  const answered = await answerSlotRequest(MANIFEST, ocrAnswer(() => reaching), { protocolVersion: PROTOCOL_VERSION, method, params, settings });
  expect(answered.status).toBe(200);
  return answered.body;
}

function resultOf(body: unknown): unknown {
  expect(body).toMatchObject({ ok: true });
  return typeof body === 'object' && body !== null ? Reflect.get(body, 'result') : undefined;
}

function refusalOf(body: unknown): { code: string; message: string } {
  expect(body).toMatchObject({ ok: false });
  const error = typeof body === 'object' && body !== null ? Reflect.get(body, 'error') : undefined;
  return { code: String(Reflect.get(error, 'code')), message: String(Reflect.get(error, 'message')) };
}

const PDF = scannedPdfOf([textImage(['ACME ROBOTICS']), textImage(['SERIES A'])]);
const PNG = pngOf(textImage(['ACME ROBOTICS']));
const pdfParams = { bytes: PDF.toString('base64'), contentType: 'application/pdf', name: 'deck.pdf', label: 'file_text' };

const priceOf = (model: string) => pricing.prices[`gemini/${model}` as keyof typeof pricing.prices];

describe('the manifest', () => {
  test('is the ocr slot, with the key secret and every number setting optional', () => {
    expect(MANIFEST).toMatchObject({ name: '@lf/gemini', slot: 'ocr', kind: 'core' });
    expect(MANIFEST.methods).toEqual([...OCR_METHODS, 'ocr.prices']);
    expect(MANIFEST.settings.map((setting) => [setting.name, setting.secret === true, setting.optional === true])).toEqual([
      ['api_key', true, false],
      ['model', false, true],
      ['model_map', false, true],
      ['max_output_tokens', false, true],
      ['max_file_bytes', false, true],
      ['request_timeout_ms', false, true],
      ['tokens_per_page', false, true],
    ]);
  });
});

describe('a read', () => {
  test('sends the file inline to the default model with the key in a header, and answers its text, pages and cost', async () => {
    const api = await fake([reading({ usage: { prompt: 1000, candidates: 500 } })]);
    const answer = OcrReadAnswer.parse(resultOf(await ask(reachingTo(api.url), 'ocr.read', pdfParams)));
    expect(api.seen).toHaveLength(1);
    expect(api.seen[0].path).toBe(`/v1beta/models/${DEFAULT_MODEL}:generateContent`);
    expect(api.seen[0].headers['x-goog-api-key']).toBe('test-key');
    expect(filePartOf(api.seen[0])).toEqual({ mimeType: 'application/pdf', data: PDF.toString('base64'), instruction: 'Transcribe this file.' });
    const price = priceOf(DEFAULT_MODEL);
    expect(answer).toEqual({ text: 'ACME ROBOTICS', pages: 2, cost: [{ label: `gemini/${DEFAULT_MODEL}`, microdollars: Math.round(1000 * price.input + 500 * price.output) }] });
    expect(answer.cost[0].microdollars).toBeGreaterThan(0);
  });

  test('reads an image as one page', async () => {
    const api = await fake([reading()]);
    const answer = OcrReadAnswer.parse(resultOf(await ask(reachingTo(api.url), 'ocr.read', { bytes: PNG.toString('base64'), contentType: 'image/png', label: 'file_text' })));
    expect(answer.pages).toBe(1);
    expect(filePartOf(api.seen[0])?.mimeType).toBe('image/png');
  });

  test('takes thought tokens as output and counts cached prompt tokens once, at the cache price', async () => {
    const api = await fake([reading({ usage: { prompt: 1000, candidates: 100, thoughts: 50, cached: 400 } })]);
    const answer = OcrReadAnswer.parse(resultOf(await ask(reachingTo(api.url), 'ocr.read', pdfParams)));
    const price = priceOf(DEFAULT_MODEL);
    expect(answer.cost[0].microdollars).toBe(Math.round(600 * price.input + 150 * price.output + 400 * (('cacheRead' in price ? price.cacheRead : undefined) ?? price.input)));
  });

  test('leaves a thought summary out of the text', async () => {
    const api = await fake([reading({ thought: 'thinking about it', text: 'THE TEXT' })]);
    expect(OcrReadAnswer.parse(resultOf(await ask(reachingTo(api.url), 'ocr.read', pdfParams))).text).toBe('THE TEXT');
  });

  test('counts a PDF with no page marks as one page, and a content type with parameters as its type', async () => {
    const api = await fake([reading()]);
    const bytes = Buffer.from('%PDF-1.4 nothing that names a page');
    const answer = OcrReadAnswer.parse(resultOf(await ask(reachingTo(api.url), 'ocr.read', { bytes: bytes.toString('base64'), contentType: 'Application/PDF; charset=binary', label: 'x' })));
    expect(answer.pages).toBe(1);
    expect(filePartOf(api.seen[0])?.mimeType).toBe('application/pdf');
  });

  test('refuses a type the API does not read, before any request', async () => {
    const api = await fake([reading()]);
    const refused = refusalOf(await ask(reachingTo(api.url), 'ocr.read', { bytes: Buffer.from('PK').toString('base64'), contentType: 'application/zip', label: 'x' }));
    expect(refused.code).toBe('unsupported_type');
    expect(refused.message).toContain('not application/zip');
    expect(api.seen).toHaveLength(0);
  });

  test('refuses bytes that are not base64, and a request without bytes', async () => {
    const api = await fake([reading()]);
    expect(refusalOf(await ask(reachingTo(api.url), 'ocr.read', { bytes: 'not base64!!', contentType: 'application/pdf', label: 'x' })).code).toBe('bad_request');
    expect(refusalOf(await ask(reachingTo(api.url), 'ocr.read', { contentType: 'application/pdf', label: 'x' })).code).toBe('bad_request');
    expect(api.seen).toHaveLength(0);
  });
});

describe('the key', () => {
  test('a missing api_key refuses by its text, before any request', async () => {
    const api = await fake([reading()]);
    for (const settings of [{}, { api_key: '' }]) {
      const refused = refusalOf(await ask(reachingTo(api.url), 'ocr.read', pdfParams, settings));
      expect(refused).toEqual({ code: 'missing_setting', message: 'a file read needs the api_key setting, a Gemini API key' });
    }
    expect(api.seen).toHaveLength(0);
  });
});

describe('the numbers the module fixes, each with a default and an override', () => {
  test('the file size: a file past max_file_bytes is refused before any request, one of exactly that size is read', async () => {
    const api = await fake([reading()]);
    const size = PDF.length;
    const refused = refusalOf(await ask(reachingTo(api.url), 'ocr.read', pdfParams, { api_key: 'test-key', max_file_bytes: String(size - 1) }));
    expect(refused).toEqual({ code: 'file_too_large', message: `deck.pdf is ${size} bytes; a file is sent to the Gemini API at most ${size - 1} bytes long (the max_file_bytes setting)` });
    expect(api.seen).toHaveLength(0);
    resultOf(await ask(reachingTo(api.url), 'ocr.read', pdfParams, { api_key: 'test-key', max_file_bytes: size }));
    expect(api.seen).toHaveLength(1);
  });

  test('the default file size is 15,000,000 bytes', async () => {
    const api = await fake([reading()]);
    const big = Buffer.alloc(DEFAULT_MAX_FILE_BYTES + 1, 1).toString('base64');
    const refused = refusalOf(await ask(reachingTo(api.url), 'ocr.read', { bytes: big, contentType: 'image/png', label: 'x' }));
    expect(refused.code).toBe('file_too_large');
    expect(refused.message).toBe(`a file is ${DEFAULT_MAX_FILE_BYTES + 1} bytes; a file is sent to the Gemini API at most ${DEFAULT_MAX_FILE_BYTES} bytes long (the max_file_bytes setting)`);
  });

  test('the output ceiling goes to the request: its default, and max_output_tokens', async () => {
    const api = await fake([reading()]);
    await ask(reachingTo(api.url), 'ocr.read', pdfParams);
    await ask(reachingTo(api.url), 'ocr.read', pdfParams, { api_key: 'test-key', max_output_tokens: 777 });
    const ceilings = api.seen.map((seen) => Reflect.get(Reflect.get(seen.body ?? {}, 'generationConfig'), 'maxOutputTokens'));
    expect(ceilings).toEqual([DEFAULT_MAX_OUTPUT_TOKENS, 777]);
  });

  test('the request wait: a reply later than request_timeout_ms is a timeout, after the retries', async () => {
    let release: () => void = () => undefined;
    const released = new Promise<void>((resolve) => void (release = resolve));
    const api = await fake([{ ...reading(), hold: released }]);
    const sleeps: number[] = [];
    const refused = refusalOf(await ask(reachingTo(api.url, sleeps), 'ocr.read', pdfParams, { api_key: 'test-key', request_timeout_ms: '50' }));
    release();
    expect(refused).toEqual({ code: 'module_error', message: 'the request to the Gemini API timed out' });
    expect(api.seen).toHaveLength(BEHAVIOUR_BACKOFF.attempts);
  });

  test.each([HOST_CALL_PAST_DEADLINE, HOST_CALL_ENDED])('a request the host says belongs to a call that is over is not tried again: %s', async (hostSays) => {
    const sleeps: number[] = [];
    let asked = 0;
    const reaching: Reaching = {
      ...reachingTo('http://127.0.0.1:9', sleeps),
      fetch: async () => {
        asked += 1;
        throw new Error(hostSays);
      },
    };
    const refused = refusalOf(await ask(reaching, 'ocr.read', pdfParams));
    expect(refused).toEqual({ code: 'module_error', message: 'the host ended the call this request was made for (the Gemini API)' });
    expect([asked, sleeps]).toEqual([1, []]);
  });

  test('the default wait is 600 seconds', () => {
    expect(DEFAULT_REQUEST_TIMEOUT_MS).toBe(600_000);
  });

  test('the price of a page: tokens_per_page at the model input price, 258 by default', async () => {
    const price = priceOf(DEFAULT_MODEL);
    expect(OcrPricesAnswer.parse(resultOf(await ask(reachingTo('http://127.0.0.1:1'), 'ocr.prices', {}))).perPage).toBeCloseTo((258 * price.input) / 1_000_000, 12);
    expect(OcrPricesAnswer.parse(resultOf(await ask(reachingTo('http://127.0.0.1:1'), 'ocr.prices', {}, { api_key: 'test-key', tokens_per_page: 1000 }))).perPage).toBeCloseTo((1000 * price.input) / 1_000_000, 12);
  });

  test.each(['max_output_tokens', 'max_file_bytes', 'request_timeout_ms', 'tokens_per_page'])('%s that cannot be read fails by its name and is never replaced by the default', async (name) => {
    const api = await fake([reading()]);
    for (const bad of ['0', '-3', 'ten', '1.5', '30s', true]) {
      const refused = refusalOf(await ask(reachingTo(api.url), 'ocr.read', pdfParams, { api_key: 'test-key', [name]: bad }));
      expect(refused.code).toBe('bad_setting');
      expect(refused.message).toContain(`the ${name} setting is ${JSON.stringify(bad)}, which is not a positive whole number`);
    }
    expect(refusalOf(await ask(reachingTo(api.url), 'ocr.prices', {}, { api_key: 'test-key', [name]: 'ten' })).code).toBe('bad_setting');
    expect(api.seen).toHaveLength(0);
    resultOf(await ask(reachingTo(api.url), 'ocr.read', pdfParams, { api_key: 'test-key', [name]: '' }));
  });
});

describe('the model', () => {
  const modelOf = (api: Fake) => /models\/([^:]+):/.exec(api.seen[0].path)?.[1];

  test('model names the reader', async () => {
    const api = await fake([reading()]);
    const answer = OcrReadAnswer.parse(resultOf(await ask(reachingTo(api.url), 'ocr.read', pdfParams, { api_key: 'test-key', model: 'gemini-3.1-pro-preview' })));
    expect(modelOf(api)).toBe('gemini-3.1-pro-preview');
    expect(answer.cost[0].label).toBe('gemini/gemini-3.1-pro-preview');
  });

  test("model_map's line for claude-sonnet-5 beats model, and a line for another name is not the reader's", async () => {
    const api = await fake([reading()]);
    await ask(reachingTo(api.url), 'ocr.read', pdfParams, { api_key: 'test-key', model: 'gemini-3.8-flash', model_map: '{"claude-sonnet-5": "gemini/gemini-3.1-pro-preview", "claude-opus-4-7": "gemini/gemini-3.8-flash"}' });
    expect(modelOf(api)).toBe('gemini-3.1-pro-preview');
  });

  test('a model with no price, a model_map that is not JSON, not an object, names a non chat model or another vendor are each refused by name', async () => {
    const api = await fake([reading()]);
    const refuse = async (settings: Record<string, unknown>) => refusalOf(await ask(reachingTo(api.url), 'ocr.read', pdfParams, { api_key: 'test-key', ...settings }));
    expect((await refuse({ model: 'gemini-nothing' })).message).toContain('gemini/gemini-nothing, which has no price');
    expect((await refuse({ model_map: '{' })).message).toContain('the model_map setting is not valid JSON');
    expect((await refuse({ model_map: '[]' })).message).toContain('the model_map setting must be a JSON object');
    expect((await refuse({ model_map: '{"nothing": "gemini/x"}' })).message).toContain('which is not a chat model');
    expect((await refuse({ model_map: '{"claude-sonnet-5": "openai/gpt"}' })).message).toContain("this module's vendor is gemini");
    expect((await refuse({ model_map: '{"claude-sonnet-5": "Gemini x"}' })).message).toContain('write it as gemini/<model>');
    expect(api.seen).toHaveLength(0);
  });
});

describe('the settings read with no request, as connect and check hand them over', () => {
  test('a setting that cannot be read is refused by its name, and the defaults and a good install pass', () => {
    expect(() => checkInstall({})).not.toThrow();
    expect(() => checkInstall({ api_key: 'test-key', model_map: '{"claude-sonnet-5": "gemini/gemini-3.8-flash"}', max_file_bytes: '1000' })).not.toThrow();
    expect(() => checkInstall({ max_output_tokens: 'many' })).toThrow('the max_output_tokens setting is "many", which is not a positive whole number');
    expect(() => checkInstall({ model_map: '{' })).toThrow('the model_map setting is not valid JSON');
  });

  test('a message built from a setting never repeats the key', () => {
    expect(() => checkInstall({ api_key: 'secret-key-1234', max_file_bytes: 'secret-key-1234' })).not.toThrow('secret-key-1234');
  });
});

describe('a read that fails', () => {
  const fails = async (script: Scripted[], settings: Record<string, unknown> = { api_key: 'test-key' }) => {
    const api = await fake(script);
    const sleeps: number[] = [];
    const refused = refusalOf(await ask(reachingTo(api.url, sleeps), 'ocr.read', pdfParams, settings));
    return { refused, api, sleeps };
  };

  test('a reply cut at the output ceiling is refused, not returned', async () => {
    const { refused } = await fails([reading({ finish: 'MAX_TOKENS' })]);
    expect(refused).toEqual({ code: 'module_error', message: `${DEFAULT_MODEL} stopped at the ${DEFAULT_MAX_OUTPUT_TOKENS} tokens of the max_output_tokens setting before the file's text was done: a transcription cut short is not returned` });
  });

  test('another finish than STOP, and a file the API refused, are failures asked once', async () => {
    const stopped = await fails([reading({ finish: 'SAFETY', finishMessage: 'blocked' })]);
    expect(stopped.refused.message).toBe("the model stopped on SAFETY (blocked) before the file's text was done");
    expect(stopped.api.seen).toHaveLength(1);
    const blocked = await fails([replyOf({ blockReason: 'OTHER' })]);
    expect(blocked.refused.message).toBe('the model refused the file (OTHER)');
    expect(blocked.api.seen).toHaveLength(1);
  });

  test('a 401 answers a text of the module with nothing from the body, asked once', async () => {
    const { refused, api } = await fails([{ status: 401, body: 'secret detail from the vendor' }]);
    expect(refused).toEqual({ code: 'module_error', message: 'the Gemini API answered 401 to the api_key setting: check that it is a current Gemini API key that may use this model' });
    expect(api.seen).toHaveLength(1);
  });

  test('a 400 keeps the vendor message and is asked once', async () => {
    const { refused, api } = await fails([{ status: 400, body: JSON.stringify({ error: { code: 400, message: 'Request payload size exceeds the limit' } }) }]);
    expect(refused.message).toBe('400 Request payload size exceeds the limit');
    expect(api.seen).toHaveLength(1);
  });

  test('a 500 is asked again with behaviour.json delays, and the read after it succeeds', async () => {
    const api = await fake([{ status: 503, body: '{}' }, { status: 500, body: '{}' }, reading()]);
    const sleeps: number[] = [];
    resultOf(await ask(reachingTo(api.url, sleeps), 'ocr.read', pdfParams));
    expect(api.seen).toHaveLength(3);
    expect(sleeps).toEqual([BEHAVIOUR_BACKOFF.initialDelayMs, BEHAVIOUR_BACKOFF.initialDelayMs * BEHAVIOUR_BACKOFF.multiple]);
  });

  test('a 429 waits the provider Retry-After and asks again', async () => {
    const api = await fake([{ status: 429, body: '{}', headers: { 'retry-after': '7' } }, reading()]);
    const sleeps: number[] = [];
    resultOf(await ask(reachingTo(api.url, sleeps), 'ocr.read', pdfParams));
    expect(sleeps).toEqual([7000]);
  });

  test('a reply that is not JSON is asked again, then fails', async () => {
    const { refused, api } = await fails([{ status: 200, body: 'not json at all' }]);
    expect(refused.message).toBe('the Gemini API answered with a body that is not JSON');
    expect(api.seen).toHaveLength(BEHAVIOUR_BACKOFF.attempts);
  });

  const costOf = (body: unknown): unknown => {
    const error = typeof body === 'object' && body !== null ? Reflect.get(body, 'error') : undefined;
    const data = typeof error === 'object' && error !== null ? Reflect.get(error, 'data') : undefined;
    return typeof data === 'object' && data !== null ? Reflect.get(data, 'cost') : undefined;
  };
  const billed = (usage: { prompt: number; candidates: number }) => {
    const price = priceOf(DEFAULT_MODEL);
    return [{ label: `gemini/${DEFAULT_MODEL}`, microdollars: Math.round(usage.prompt * price.input + usage.candidates * price.output) }];
  };

  test.each([
    ['the output ceiling', { finish: 'MAX_TOKENS' }],
    ['a SAFETY stop', { finish: 'SAFETY' }],
    ['a RECITATION stop', { finish: 'RECITATION' }],
    ['a file the API refused', { blockReason: 'OTHER', text: undefined }],
  ])('a read the vendor billed and that failed at %s carries what it cost in its refusal', async (_, reply) => {
    const usage = { prompt: 1000, candidates: 32000 };
    const api = await fake([reading({ ...reply, usage })]);
    const body = await ask(reachingTo(api.url), 'ocr.read', pdfParams);
    expect(refusalOf(body).code).toBe('module_error');
    expect(costOf(body)).toEqual(billed(usage));
  });

  test('the cost of every attempt that carried token counts is in the refusal, and an attempt that carried none adds nothing', async () => {
    const usage = { prompt: 1000, candidates: 32000 };
    const api = await fake([{ status: 500, body: '{}' }, reading({ finish: 'MAX_TOKENS', usage })]);
    const body = await ask(reachingTo(api.url), 'ocr.read', pdfParams);
    expect(api.seen).toHaveLength(2);
    expect(costOf(body)).toEqual(billed(usage));
  });

  test('an answer with no candidate is a failure, not empty text, and carries what its prompt cost', async () => {
    const api = await fake([{ status: 200, body: JSON.stringify({ usageMetadata: { promptTokenCount: 5 } }) }]);
    const body = await ask(reachingTo(api.url), 'ocr.read', pdfParams);
    expect(refusalOf(body)).toEqual({ code: 'module_error', message: 'the Gemini API answered no candidate for the file' });
    expect(api.seen).toHaveLength(1);
    expect(costOf(body)).toEqual(billed({ prompt: 5, candidates: 0 }));
  });

  test('a failure that carried no token counts carries no cost', async () => {
    const body = await ask(reachingTo((await fake([{ status: 401, body: '{}' }])).url), 'ocr.read', pdfParams);
    expect(refusalOf(body).code).toBe('module_error');
    expect(costOf(body)).toBeUndefined();
    const notJson = await ask(reachingTo((await fake([{ status: 200, body: 'not json at all' }])).url), 'ocr.read', pdfParams);
    expect(costOf(notJson)).toBeUndefined();
  });

  test('a connection that cannot be made is a failure by its kind', async () => {
    const refused = refusalOf(await ask(reachingTo('http://127.0.0.1:1'), 'ocr.read', pdfParams));
    expect(refused).toEqual({ code: 'module_error', message: 'could not connect to the Gemini API' });
  });
});

describe('no part of the key is in what any failure answers', () => {
  const key = 'AIzaSyMadeUp-7Qx9ZpL2vR4mN8kT0aB3';
  const parts = [key, 'MadeUp-7Qx9', '7Qx9ZpL2vR4mN8kT', 'ZpL2vR4m'];
  const cases: Array<[string, Scripted[], Record<string, unknown>]> = [
    ['a refusal whose message repeats the key', [{ status: 400, body: JSON.stringify({ error: { code: 400, message: `API key not valid: ${key}` } }) }], {}],
    ['a server error that repeats the key, retried to the end', [{ status: 500, body: JSON.stringify({ error: { message: `upstream saw ${key}` } }) }], {}],
    ['a model_map line that repeats the key', [reading()], { model_map: `{"claude-sonnet-5": "${key}"}` }],
  ];
  test.each(cases)('%s', async (_name, script, more) => {
    const api = await fake(script);
    const body = await ask(reachingTo(api.url), 'ocr.read', pdfParams, { api_key: key, ...more });
    const words = JSON.stringify(body);
    expect(words).toContain('"ok":false');
    for (const part of parts) expect(words).not.toContain(part);
  });

  test('a successful read puts the key in no cost label', async () => {
    const api = await fake([reading()]);
    const words = JSON.stringify(await ask(reachingTo(api.url), 'ocr.read', pdfParams, { api_key: key, model: 'gemini-3.8-flash' }));
    for (const part of parts) expect(words).not.toContain(part);
  });
});

describe("the ocr slot's conformance cases, over the wire against the fake", () => {
  let vendor: Fake;
  let served: ServedSlot;
  beforeEach(async () => {
    vendor = await fakeGeminiApi([reading({ text: 'ACME ROBOTICS' })]);
    served = await serveSlot({ manifest: MANIFEST, answer: ocrAnswer(() => reachingTo(vendor.url)) });
  });
  afterEach(async () => {
    await served.close();
    await vendor.close();
  });
  for (const conformance of [...commonSlotCases('ocr', OCR_METHODS), ...ocrSlotCases]) {
    test(conformance.name, async () => {
      await conformance.run(new SlotClient(served.address, { api_key: 'test-key' }));
    });
  }
});
