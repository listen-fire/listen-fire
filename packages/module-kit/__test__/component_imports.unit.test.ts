// What a component's request, or a URL it hands its host, comes to in Node:
// checked by the host `fetch` will connect to, sent with its redirects handed
// back, and refused when the embedder's fetch followed one anyway. And the
// random bytes Node lends a component.

import { fetchAsModule, getRandomBytes, MOST_RANDOM_BYTES_PER_CALL } from '../component_imports';

const hosts = { declared: ['api.airtable.com'], user: ['127.0.0.1'] };

function recording(answer: () => Response = () => new Response('ok')): { fetch: typeof fetch; asked: Array<{ url: string; redirect: RequestRedirect | undefined }> } {
  const asked: Array<{ url: string; redirect: RequestRedirect | undefined }> = [];
  return {
    asked,
    fetch: async (input, init) => {
      asked.push({ url: String(input), redirect: init?.redirect });
      return answer();
    },
  };
}

test('a request goes out through fetch with its redirects handed back', async () => {
  const { fetch, asked } = recording();
  const fetched = await fetchAsModule({ url: new URL('https://api.airtable.com/v0/meta'), fetch, hosts });
  expect(fetched.kind).toBe('answered');
  expect(asked).toEqual([{ url: 'https://api.airtable.com/v0/meta', redirect: 'manual' }]);
});

test('the host checked is the one the URL connects to, not only the one its authority names', async () => {
  const { fetch, asked } = recording();
  const fetched = await fetchAsModule({ url: new URL('http://127.0.0.1@intranet.example/x'), authority: '127.0.0.1', fetch, hosts });
  expect(fetched).toEqual({ kind: 'denied', what: 'intranet.example' });
  expect(asked).toEqual([]);
});

test('a URL over anything but http or https is refused before it is fetched', async () => {
  const { fetch, asked } = recording();
  expect(await fetchAsModule({ url: new URL('file://127.0.0.1/etc/passwd'), fetch, hosts })).toEqual({ kind: 'denied', what: 'anything over file' });
  expect(asked).toEqual([]);
});

test("an answer the embedder's fetch reached by following a redirect is refused by name", async () => {
  const { fetch } = recording(() => Object.defineProperty(new Response('moved on'), 'redirected', { value: true }));
  const fetched = await fetchAsModule({ url: new URL('http://127.0.0.1:5123/x'), fetch, hosts });
  expect(fetched).toEqual({ kind: 'followed', message: expect.stringMatching(/followed a redirect .*must be sent with redirect: 'manual'/) });
});

test('an answer from a host the module may not reach is refused by name', async () => {
  const { fetch } = recording(() => Object.defineProperty(new Response('elsewhere'), 'url', { value: 'http://intranet.example/x' }));
  const fetched = await fetchAsModule({ url: new URL('http://127.0.0.1:5123/x'), fetch, hosts });
  expect(fetched).toEqual({ kind: 'followed', message: expect.stringMatching(/it answered from intranet\.example/) });
});

test('random bytes are as many as asked, fresh each time, and at most the limit in one answer', () => {
  expect(getRandomBytes(0n)).toEqual(new Uint8Array(0));
  const first = getRandomBytes(32n);
  const second = getRandomBytes(32n);
  expect(first).toHaveLength(32);
  expect(Buffer.from(first).equals(Buffer.from(second))).toBe(false);
  // A short answer, which WASI allows: the component asks again for the rest.
  expect(getRandomBytes(BigInt(MOST_RANDOM_BYTES_PER_CALL) + 1n)).toHaveLength(MOST_RANDOM_BYTES_PER_CALL);
  expect(getRandomBytes(2n ** 64n - 1n)).toHaveLength(MOST_RANDOM_BYTES_PER_CALL);
});
