// What the client sends again after a failure, and what it never does: a read
// (getFile) is sent again, a write is not once it may have applied. Telegram's
// URLs carry the bot token, so no error text may. Each test counts the
// requests the stand-in for Telegram received.

import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';

import { retryingTelegramFetch, TelegramClient } from '../write';

afterEach(() => jest.useRealTimers());

const TOKEN = '123456:SECRET-bot_token';
const BASE = 'http://bot.test';

type Answer = () => Response | Error;

/** A fetch that answers each request in turn with the next answer (the last one again and again), and counts them. */
function scripted(answers: Answer[]): { fetchImpl: typeof fetch; urls: string[] } {
  const urls: string[] = [];
  const fetchImpl: typeof fetch = async (input) => {
    urls.push(String(input));
    // Made fresh each time: a body is read once, and the kit lets the failed ones go.
    const next = answers[Math.min(urls.length, answers.length) - 1]();
    if (next instanceof Error) throw next;
    return next;
  };
  return { fetchImpl, urls };
}

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };
const sentOk = (): Response => new Response(JSON.stringify({ ok: true, result: { message_id: 7, chat: { id: 42 } } }));
const fileOk = (): Response => new Response(JSON.stringify({ ok: true, result: { file_id: 'F', file_unique_id: 'U', file_path: 'documents/F.bin' } }));
const failed = (code: number, description: string, extra: Record<string, unknown> = {}, headers: Record<string, string> = {}) => (): Response =>
  new Response(JSON.stringify({ ok: false, error_code: code, description, ...extra }), { status: code, headers });
const lostAnswer = (): Error => Object.assign(new TypeError('fetch failed'), { cause: Object.assign(new Error('read ECONNRESET'), { code: 'ECONNRESET' }) });
const neverConnected = (): Error => Object.assign(new TypeError('fetch failed'), { cause: Object.assign(new Error('connect ECONNREFUSED'), { code: 'ECONNREFUSED' }) });

function clientOver(fetchImpl: typeof fetch): TelegramClient {
  return new TelegramClient(TOKEN, BASE, fetchImpl, { log: silent });
}

/** Runs the call to its end with the clock moved on, so the waits cost no time. */
async function settled<T>(call: Promise<T>): Promise<T | unknown> {
  const outcome = call.catch((error: unknown) => error);
  await jest.advanceTimersByTimeAsync(120_000);
  return outcome;
}

function asError(outcome: unknown): Error {
  if (!(outcome instanceof Error)) throw new Error(`expected an error, got ${String(outcome)}`);
  return outcome;
}

/** Every message down an error's causes: none may carry the token. */
function textsOf(error: unknown): string[] {
  const texts: string[] = [];
  for (let e: unknown = error, depth = 0; e instanceof Error && depth < 6; e = e.cause, depth++) texts.push(`${e.name}: ${e.message}`, e.stack ?? '');
  return texts;
}

function expectNoToken(error: unknown): void {
  for (const text of textsOf(error)) expect(text).not.toContain(TOKEN);
}

const writes: Array<{ method: string; call: (client: TelegramClient) => Promise<unknown> }> = [
  { method: 'sendMessage', call: (c) => c.sendMessage({ chat_id: '42', text: 'hi' }) },
  { method: 'answerCallbackQuery', call: (c) => c.answerCallbackQuery({ callback_query_id: 'cb1' }) },
  { method: 'editMessageReplyMarkup', call: (c) => c.editMessageReplyMarkup({ chat_id: '42', message_id: 7 }) },
  { method: 'setWebhook', call: (c) => c.setWebhook({ url: 'https://hook.test/x', secretToken: 'abc' }) },
  { method: 'deleteWebhook', call: (c) => c.deleteWebhook() },
];

/** What each write needs the stand in to answer with when it succeeds. */
const succeeded = (method: string): Response =>
  method === 'sendMessage' ? sentOk() : new Response(JSON.stringify({ ok: true, result: method === 'editMessageReplyMarkup' ? { message_id: 7 } : true }));

const mayHaveApplied: Array<[string, Answer]> = [
  ['a 500', failed(500, 'Internal Server Error')],
  ['a 502', failed(502, 'Bad Gateway')],
  ['a 408', failed(408, 'Request Timeout')],
  ['a lost answer', lostAnswer],
];

const readFailures: Array<[string, Answer]> = [
  ['a 500', failed(500, 'Internal Server Error')],
  ['a 429 with a wait in the body', failed(429, 'Too Many Requests: retry after 1', { parameters: { retry_after: 1 } })],
  ['a 429 with a Retry-After', failed(429, 'Too Many Requests', {}, { 'Retry-After': '1' })],
  ['a lost answer', lostAnswer],
];

describe.each(writes)('$method, a write', ({ method, call }) => {
  it.each(mayHaveApplied)('is sent once and reported as "may have applied" after %s', async (_name, answer) => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([answer, () => succeeded(method)]);
    const outcome = asError(await settled(call(clientOver(fetchImpl))));
    expect(outcome).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(urls).toHaveLength(1);
    expect(outcome.message).toContain(`Telegram ${method}`);
    expectNoToken(outcome);
  });

  it('is sent again after a 429 that says how long to wait, and the answer is the second one', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([failed(429, 'Too Many Requests: retry after 2', { parameters: { retry_after: 2 } }), () => succeeded(method)]);
    const pending = call(clientOver(fetchImpl));
    await jest.advanceTimersByTimeAsync(1500);
    expect(urls).toHaveLength(1);
    await jest.advanceTimersByTimeAsync(1000);
    await pending;
    expect(urls).toHaveLength(2);
  });

  it('is sent again after a connection that was never made', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([neverConnected, () => succeeded(method)]);
    const pending = settled(call(clientOver(fetchImpl)));
    await pending;
    expect(urls).toHaveLength(2);
  });

  it('is not sent again after a 400, and says it was not applied', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([failed(400, 'Bad Request: chat not found'), () => succeeded(method)]);
    const outcome = asError(await settled(call(clientOver(fetchImpl))));
    expect(outcome).toBeInstanceOf(WriteNotAppliedError);
    expect(outcome.message).toBe(`Telegram ${method} failed (status 400, code 400): Bad Request: chat not found`);
    expect(urls).toHaveLength(1);
  });

  it('is not sent again after a 401, and names the credential to reconnect', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([failed(401, 'Unauthorized'), () => succeeded(method)]);
    const outcome = asError(await settled(call(clientOver(fetchImpl))));
    expect(outcome).toBeInstanceOf(WriteNotAppliedError);
    expect(outcome.message).toContain('@lf/telegram');
    expect(urls).toHaveLength(1);
    expectNoToken(outcome);
  });

  it('is not sent again after a 401 whose body is not JSON', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([() => new Response('<html>nope</html>', { status: 401 }), () => succeeded(method)]);
    const outcome = asError(await settled(call(clientOver(fetchImpl))));
    expect(outcome).toBeInstanceOf(WriteNotAppliedError);
    expect(outcome.message).toContain('@lf/telegram');
    expect(urls).toHaveLength(1);
  });
});

/** A 200 whose body starts and then fails, as a connection that drops while the answer is read. */
const droppedMidBody = (): Response =>
  new Response(
    new ReadableStream({
      start(controller) {
        controller.enqueue(new TextEncoder().encode('{"ok":'));
        controller.error(new Error('socket hang up'));
      },
    }),
  );

describe.each(writes)('$method, a write whose 200 answer drops while its body is read', ({ call }) => {
  it('may have been applied, and is sent once', async () => {
    const { fetchImpl, urls } = scripted([droppedMidBody]);
    const outcome = asError(await call(clientOver(fetchImpl)).catch((error: unknown) => error));
    expect(outcome).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(urls).toHaveLength(1);
  });
});

describe('a write answered with success and no usable result', () => {
  it('may have been applied', async () => {
    const { fetchImpl } = scripted([() => new Response(JSON.stringify({ ok: true }))]);
    const outcome = asError(await clientOver(fetchImpl).sendMessage({ chat_id: '42', text: 'hi' }).catch((error: unknown) => error));
    expect(outcome).toBeInstanceOf(WriteMayHaveAppliedError);
  });
});

describe('a 429 on a write', () => {
  it('waits for the Retry-After header when there is one', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([failed(429, 'Too Many Requests', {}, { 'Retry-After': '3' }), sentOk]);
    const pending = clientOver(fetchImpl).sendMessage({ chat_id: '42', text: 'hi' });
    await jest.advanceTimersByTimeAsync(2500);
    expect(urls).toHaveLength(1);
    await jest.advanceTimersByTimeAsync(1000);
    await pending;
    expect(urls).toHaveLength(2);
  });

  it('waits for parameters.retry_after in the body when there is no header', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([failed(429, 'Too Many Requests: retry after 5', { parameters: { retry_after: 5 } }), sentOk]);
    const pending = clientOver(fetchImpl).sendMessage({ chat_id: '42', text: 'hi' });
    await jest.advanceTimersByTimeAsync(4500);
    expect(urls).toHaveLength(1);
    await jest.advanceTimersByTimeAsync(1000);
    await pending;
    expect(urls).toHaveLength(2);
  });

  it('prefers the header over the body', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([failed(429, 'Too Many Requests', { parameters: { retry_after: 60 } }, { 'Retry-After': '1' }), sentOk]);
    const pending = clientOver(fetchImpl).sendMessage({ chat_id: '42', text: 'hi' });
    await jest.advanceTimersByTimeAsync(1500);
    await pending;
    expect(urls).toHaveLength(2);
  });

  it('is sent again after a short wait when neither names one', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([failed(429, 'Too Many Requests'), sentOk]);
    const pending = clientOver(fetchImpl).sendMessage({ chat_id: '42', text: 'hi' });
    await jest.advanceTimersByTimeAsync(10_000);
    await pending;
    expect(urls).toHaveLength(2);
  });

  it('fails at once, not applied, when Telegram asks for more waiting than the budget', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([failed(429, 'Too Many Requests: retry after 90', { parameters: { retry_after: 90 } }), sentOk]);
    const outcome = asError(await settled(clientOver(fetchImpl).sendMessage({ chat_id: '42', text: 'hi' })));
    expect(outcome).toBeInstanceOf(WriteNotAppliedError);
    expect(outcome.message).toMatch(/^Telegram sendMessage failed: HTTP 429/);
    expect(outcome.message).toContain('asked to wait 90s');
    expect(urls).toHaveLength(1);
    expectNoToken(outcome);
  });

  it('is given up on after four tries, not applied', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([failed(429, 'Too Many Requests', { parameters: { retry_after: 1 } })]);
    const outcome = asError(await settled(clientOver(fetchImpl).sendMessage({ chat_id: '42', text: 'hi' })));
    expect(outcome).toBeInstanceOf(WriteNotAppliedError);
    expect(outcome.message).toMatch(/^Telegram sendMessage failed: HTTP 429 after 4 attempts/);
    expect(urls).toHaveLength(4);
    expectNoToken(outcome);
  });
});

describe('getFile, a read although it is a POST', () => {
  it.each(readFailures)('is sent again after %s', async (_name, answer) => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([answer, fileOk]);
    const outcome = await settled(clientOver(fetchImpl).getFile('F'));
    expect(outcome).toMatchObject({ file_path: 'documents/F.bin' });
    expect(urls).toHaveLength(2);
  });

  it('gives up after four tries with the vendor name first and a plain error', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([failed(500, 'Internal Server Error')]);
    const outcome = asError(await settled(clientOver(fetchImpl).getFile('F')));
    expect(outcome).not.toBeInstanceOf(WriteMayHaveAppliedError);
    expect(outcome.message).toMatch(/^Telegram getFile failed: HTTP 500 after 4 attempts/);
    expect(urls).toHaveLength(4);
    expectNoToken(outcome);
  });

  it('names the credential on a 401, in a plain error, after one try', async () => {
    const { fetchImpl, urls } = scripted([failed(401, 'Unauthorized'), fileOk]);
    const outcome = asError(await clientOver(fetchImpl).getFile('F').catch((error: unknown) => error));
    expect(outcome).not.toBeInstanceOf(WriteNotAppliedError);
    expect(outcome.message).toContain('@lf/telegram');
    expect(urls).toHaveLength(1);
    expectNoToken(outcome);
  });

  it('keeps its old text for a refusal', async () => {
    const { fetchImpl } = scripted([failed(400, 'Bad Request: wrong file_id')]);
    const outcome = asError(await clientOver(fetchImpl).getFile('F').catch((error: unknown) => error));
    expect(outcome.message).toBe('Telegram getFile failed (status 400, code 400): Bad Request: wrong file_id');
  });
});

describe('the token', () => {
  it('is kept out of an error the host\'s fetch throws that quotes the URL it was asked for', async () => {
    jest.useFakeTimers();
    const quoting = async (input: Parameters<typeof fetch>[0]): Promise<Response> => {
      throw new Error(`connect to ${String(input)} failed`);
    };
    const outcome = asError(await settled(clientOver(quoting).sendMessage({ chat_id: '42', text: 'hi' })));
    expect(outcome).toBeInstanceOf(WriteMayHaveAppliedError);
    expectNoToken(outcome);
  });

  it('is kept out of the retry log lines', async () => {
    jest.useFakeTimers();
    const lines: string[] = [];
    const log = { ...silent, warn: (line: string) => void lines.push(line) };
    const { fetchImpl } = scripted([failed(500, 'x'), fileOk]);
    const pending = new TelegramClient(TOKEN, BASE, fetchImpl, { log }).getFile('F');
    await jest.advanceTimersByTimeAsync(10_000);
    await pending;
    expect(lines.length).toBeGreaterThan(0);
    for (const line of lines) expect(line).not.toContain(TOKEN);
  });

  it('is kept out of the retry log line for a failed connection that quotes the URL', async () => {
    jest.useFakeTimers();
    const lines: string[] = [];
    const log = { ...silent, warn: (line: string) => void lines.push(line) };
    let tried = 0;
    const quoting = async (input: Parameters<typeof fetch>[0]): Promise<Response> => {
      tried++;
      if (tried === 1) throw Object.assign(new Error(`connect to ${String(input)} failed`), { cause: Object.assign(new Error('read ECONNRESET'), { code: 'ECONNRESET' }) });
      return fileOk();
    };
    const pending = new TelegramClient(TOKEN, BASE, quoting, { log }).getFile('F');
    await jest.advanceTimersByTimeAsync(10_000);
    await pending;
    expect(lines.length).toBeGreaterThan(0);
    for (const line of lines) expect(line).not.toContain(TOKEN);
  });

  it('keeps an abort an abort, with no token in it', async () => {
    const aborting = async (input: Parameters<typeof fetch>[0]): Promise<Response> => {
      throw Object.assign(new Error(`request to ${String(input)} aborted`), { name: 'AbortError' });
    };
    const outcome = asError(await clientOver(aborting).sendMessage({ chat_id: '42', text: 'hi' }).catch((error: unknown) => error));
    expect(outcome.name).toBe('AbortError');
    expectNoToken(outcome);
  });

  it('is kept out of the vendor\'s own description of a refusal', async () => {
    const { fetchImpl } = scripted([failed(400, `Bad Request: cannot reach ${BASE}/bot${TOKEN}/sendMessage`)]);
    const outcome = asError(await clientOver(fetchImpl).sendMessage({ chat_id: '42', text: 'hi' }).catch((error: unknown) => error));
    expect(outcome).toBeInstanceOf(WriteNotAppliedError);
    expect(outcome.message).toContain('<bot-token>');
    expectNoToken(outcome);
  });

  it('is kept out of an error a file download throws that quotes the URL', async () => {
    const quoting = async (input: Parameters<typeof fetch>[0]): Promise<Response> => {
      throw new Error(`connect to ${String(input)} refused`);
    };
    const outcome = asError(await clientOver(quoting).downloadFile('documents/F.bin').catch((error: unknown) => error));
    expect(outcome.message).toContain('<bot-token>');
    expectNoToken(outcome);
  });

  it('is kept out of an error that quotes it URL encoded', async () => {
    const quoting = async (): Promise<Response> => {
      throw new Error(`connect to ${BASE}/bot${encodeURIComponent(TOKEN)}/sendMessage refused`);
    };
    const outcome = asError(await clientOver(quoting).sendMessage({ chat_id: '42', text: 'hi' }).catch((error: unknown) => error));
    expect(outcome.message).toContain('<bot-token>');
    expectNoToken(outcome);
  });

  it('is still in the URL the request goes to', async () => {
    const { fetchImpl, urls } = scripted([sentOk]);
    await clientOver(fetchImpl).sendMessage({ chat_id: '42', text: 'hi' });
    expect(urls).toEqual([`${BASE}/bot${TOKEN}/sendMessage`]);
  });
});

/** Every text down an error's causes at any depth, whatever a cause is (a loop ends the walk). */
function everyText(value: unknown, seen = new Set<unknown>()): string[] {
  if (typeof value !== 'object' || value === null) return [String(value)];
  if (seen.has(value)) return [];
  seen.add(value);
  if (!(value instanceof Error)) return [JSON.stringify(value)];
  return [`${value.name}: ${value.message}`, value.stack ?? '', ...everyText(value.cause, seen)];
}

describe('the token in an error\'s whole cause chain', () => {
  const quoted = `${BASE}/file/bot${TOKEN}/documents/F.bin`;
  const forms = [TOKEN, encodeURIComponent(TOKEN)];

  async function thrownThrough(error: Error): Promise<Error> {
    jest.useFakeTimers();
    const fetching = retryingTelegramFetch(async () => { throw error; }, { botToken: TOKEN });
    return asError(await settled(fetching(quoted)));
  }

  function expectNoTokenAnywhere(outcome: unknown): void {
    for (const text of everyText(outcome)) for (const form of forms) expect(text).not.toContain(form);
  }

  for (const form of forms) {
    const quoting = `socket of ${quoted.replace(TOKEN, form)} closed`;

    it(`masks a token (${form === TOKEN ? 'plain' : 'URL encoded'}) at depth 7`, async () => {
      let deepest: Error = new Error(quoting);
      for (let level = 0; level < 7; level++) deepest = new Error(`level ${level}`, { cause: deepest });
      expectNoTokenAnywhere(await thrownThrough(deepest));
    });

    it(`ends a looped chain with the token (${form === TOKEN ? 'plain' : 'URL encoded'}) masked`, async () => {
      const first = new Error(quoting);
      const second = new Error('second', { cause: first });
      Object.assign(first, { cause: second });
      expectNoTokenAnywhere(await thrownThrough(first));
    });

    it(`masks a string cause (${form === TOKEN ? 'plain' : 'URL encoded'})`, async () => {
      const outcome = await thrownThrough(new Error('failed', { cause: quoting }));
      expectNoTokenAnywhere(outcome);
      expect(everyText(outcome).join('\n')).toContain('<bot-token>');
    });

    it(`masks an object cause with the token in a field (${form === TOKEN ? 'plain' : 'URL encoded'})`, async () => {
      const outcome = await thrownThrough(new Error('failed', { cause: { url: quoting, status: 500 } }));
      expectNoTokenAnywhere(outcome);
      expect(everyText(outcome).join('\n')).toContain('<bot-token>');
    });
  }
});
