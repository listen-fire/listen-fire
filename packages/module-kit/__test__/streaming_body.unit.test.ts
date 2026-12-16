// Request bodies from sources: which a retry sends again, how a multipart form
// is framed, and that every request a call sends names the call.

import { fetchAs, CALL_HEADER } from '../component/call';
import { MultipartLengthError, multipartForm } from '../multipart';
import { RetriesExhaustedError, retryingFetch } from '../retry_fetch';
import { canBeSentAgain, streamingFetch } from '../request_body';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from '../write_outcome';

const URL_ = 'https://api.example.com/upload';
const enc = new TextEncoder();
const dec = new TextDecoder();

async function* once(...pieces: string[]): AsyncGenerator<Uint8Array> {
  for (const piece of pieces) yield enc.encode(piece);
}

async function drain(body: unknown): Promise<string> {
  if (body === undefined || body === null) return '';
  if (typeof body === 'string') return body;
  if (typeof body === 'function') return drain(body());
  if (body instanceof Uint8Array) return dec.decode(body);
  if (typeof body === 'object' && typeof Reflect.get(body, Symbol.asyncIterator) === 'function') {
    let text = '';
    for await (const chunk of Object(body)) text += dec.decode(chunk);
    return text;
  }
  throw new TypeError('a body this test does not read');
}

/** A vendor answering `statuses` in turn; what each attempt carried is in `seen`. */
function vendor(statuses: number[]) {
  const seen: Array<{ body: string; call: string | null }> = [];
  const impl: typeof fetch = async (_input, init) => {
    const text = await drain(init?.body);
    const headers = new Headers(init?.headers);
    seen.push({ body: text, call: headers.get(CALL_HEADER) });
    return new Response('{}', { status: statuses.shift() ?? 200 });
  };
  return { impl, seen };
}

const quick = { sleep: async () => undefined, random: () => 0, now: () => 0 };

describe('a body a retry can send again', () => {
  test('a function that opens a source is opened again, and the whole body goes out each time', async () => {
    const { impl, seen } = vendor([429, 200]);
    const send = streamingFetch(retryingFetch(impl, quick));
    const response = await send(URL_, { method: 'POST', body: () => once('ab', 'cd') });
    expect(response.status).toBe(200);
    expect(seen.map((attempt) => attempt.body)).toEqual(['abcd', 'abcd']);
  });

  test('bytes and text are sent again', async () => {
    const { impl, seen } = vendor([429, 200]);
    await retryingFetch(impl, quick)(URL_, { method: 'POST', body: 'text' });
    expect(seen.map((attempt) => attempt.body)).toEqual(['text', 'text']);
  });
});

describe('a body read once is not sent again, by name', () => {
  test('a write the vendor refused (429) throws WriteNotAppliedError saying the body could not be sent again', async () => {
    const { impl, seen } = vendor([429, 200]);
    const failure = await streamingFetch(retryingFetch(impl, quick))(URL_, { method: 'POST', body: once('abcd') }).catch((error: unknown) => error);
    expect(failure).toBeInstanceOf(WriteNotAppliedError);
    expect(String(Reflect.get(Object(failure), 'message'))).toContain('the request body can be read only once, so it could not be sent again');
    expect(seen).toHaveLength(1);
  });

  test('a write that may have reached the vendor (500) is still the existing may-have-applied error', async () => {
    const { impl } = vendor([500]);
    const failure = await streamingFetch(retryingFetch(impl, quick))(URL_, { method: 'POST', body: once('abcd') }).catch((error: unknown) => error);
    expect(failure).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(String(Reflect.get(Object(failure), 'message'))).toContain('the write may have been applied, so it was not sent again');
  });

  test('a read with a body read once throws RetriesExhaustedError saying the same', async () => {
    const { impl, seen } = vendor([503, 200]);
    const failure = await streamingFetch(retryingFetch(impl, { ...quick, declared: { onlyReads: [{ method: 'POST', path: '/upload' }] } }))(URL_, { method: 'POST', body: once('q') }).catch((error: unknown) => error);
    expect(failure).toBeInstanceOf(RetriesExhaustedError);
    expect(String(Reflect.get(Object(failure), 'message'))).toContain('could not be sent again');
    expect(seen).toHaveLength(1);
  });

  test('which bodies can be sent again', () => {
    expect([undefined, null, 'a', new Uint8Array(1), () => once('a')].map(canBeSentAgain)).toEqual([true, true, true, true, true]);
    expect([once('a'), new ReadableStream()].map(canBeSentAgain)).toEqual([false, false]);
  });
});

describe('every request names its call', () => {
  test('each attempt of a retried request carries the call, and a body function still opens each time', async () => {
    const { impl, seen } = vendor([429, 429, 200]);
    const send = streamingFetch(retryingFetch(fetchAs('7', impl), quick));
    await send(URL_, { method: 'POST', body: () => once('z'), headers: { [CALL_HEADER]: 'someone-else' } });
    expect(seen).toEqual([
      { body: 'z', call: '7' },
      { body: 'z', call: '7' },
      { body: 'z', call: '7' },
    ]);
  });
});

describe('a multipart form', () => {
  const file = (source: string, over: Partial<Parameters<typeof multipartForm>[0]['files'][number]> = {}) => ({
    name: 'file',
    filename: 'a.txt',
    contentType: 'text/plain',
    length: enc.encode(source).length,
    source: () => once(source.slice(0, 2), source.slice(2)),
    ...over,
  });

  async function wire(form: ReturnType<typeof multipartForm>): Promise<string> {
    const body = typeof form.body === 'function' ? form.body() : form.body;
    return drain(body);
  }

  test('is framed as the standard says, and its Content-Length is exactly what is sent', async () => {
    const form = multipartForm({ fields: { title: 'T' }, files: [file('hello world')], boundary: 'BB' });
    const text = await wire(form);
    expect(text).toBe(
      '--BB\r\nContent-Disposition: form-data; name="title"\r\n\r\nT\r\n' +
        '--BB\r\nContent-Disposition: form-data; name="file"; filename="a.txt"\r\nContent-Type: text/plain\r\n\r\nhello world\r\n' +
        '--BB--\r\n',
    );
    expect(enc.encode(text).length).toBe(form.contentLength);
    expect(form.headers).toEqual({ 'content-type': 'multipart/form-data; boundary=BB', 'content-length': String(form.contentLength) });
  });

  test('takes several file parts, and counts bytes not characters', async () => {
    const form = multipartForm({ files: [file('héllo'), file('日本', { name: 'second', filename: 'b.bin' })] });
    expect(enc.encode(await wire(form)).length).toBe(form.contentLength);
  });

  test('a quote or a line break in a name or file name cannot break the form', async () => {
    const form = multipartForm({ fields: [['we"ird\nname', 'v']], files: [file('x', { filename: 'a"b\r\nContent-Type: evil.txt' })], boundary: 'BB' });
    const text = await wire(form);
    expect(text).toContain('name="we%22ird%0Aname"');
    expect(text).toContain('filename="a%22b%0D%0AContent-Type: evil.txt"');
    expect(text.split('\r\n').filter((line) => line.startsWith('Content-Type:'))).toEqual(['Content-Type: text/plain']);
    expect(enc.encode(text).length).toBe(form.contentLength);
  });

  test('picks a random boundary for each form, absent from the small fields', () => {
    const one = multipartForm({ files: [file('a')] });
    const two = multipartForm({ files: [file('a')] });
    expect(one.contentType).not.toBe(two.contentType);
    expect(() => multipartForm({ fields: { x: 'BB' }, files: [], boundary: 'BB' })).toThrow('the boundary occurs in a field');
  });

  test('refuses a part of unknown length, by name', () => {
    expect(() => multipartForm({ files: [file('a', { length: Number.NaN })] })).toThrow('the multipart part "file" needs its length in bytes');
  });

  test('a source that ends short or runs long fails the send with MultipartLengthError', async () => {
    await expect(wire(multipartForm({ files: [file('abcd', { length: 9 })] }))).rejects.toBeInstanceOf(MultipartLengthError);
    await expect(wire(multipartForm({ files: [file('abcd', { length: 2 })] }))).rejects.toThrow('held more than the 2 bytes');
  });

  test('is a function that opens again when every part is, and a single source when one part can be read only once', async () => {
    const again = multipartForm({ files: [file('abc')] });
    expect(canBeSentAgain(again.body)).toBe(true);
    expect(await wire(again)).toBe(await wire(again));
    const single = multipartForm({ files: [file('abc', { source: once('abc') })] });
    expect(canBeSentAgain(single.body)).toBe(false);
  });

  test('sent through a retry, the whole form goes out again on a 429', async () => {
    const { impl, seen } = vendor([429, 200]);
    const form = multipartForm({ files: [file('payload')] });
    await streamingFetch(retryingFetch(impl, quick))(URL_, { method: 'POST', body: form.body, headers: form.headers });
    expect(seen).toHaveLength(2);
    expect(seen[0].body).toBe(seen[1].body);
    expect(enc.encode(seen[1].body).length).toBe(form.contentLength);
  });
});
