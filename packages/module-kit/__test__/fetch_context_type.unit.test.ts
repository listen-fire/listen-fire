// Which fetch a module's context has: a module defined with `defineFilesModule` is built as a component, where a request
// body may be a function or a source read once; a module defined with `defineModule` keeps the standard fetch, and the
// Node server's fetch refuses such a body by name before anything is sent. The `@ts-expect-error` lines are the type
// tests: `tsc` fails on them if the type stops refusing what it should.

import type { PluginDeclaration } from 'engine-contracts';

import { defineFilesModule, defineModule } from '../define';
import { retryingFetch } from '../retry_fetch';
import { fetchWithoutStreamedBodies, STREAMED_BODY_REFUSED, type RequestBodySource, type StreamingFetch } from '../request_body';

const plugin: PluginDeclaration = {
  priced: false,
  pure: true,
  signature: { name: 'noop', description: 'Does nothing.', params: [], dataDependency: 'none', additions: {}, effects: {}, output: { kind: 'value', type: { kind: 'string' } } },
};

async function* source(): AsyncGenerator<Uint8Array> {
  yield new TextEncoder().encode('bytes');
}

const standard = defineModule({
  kind: 'plugin',
  name: '@lf/standard-fetch',
  credentials: [{ name: 'token', kind: 'static', fields: [{ name: 'token' }] }],
  plugins: [plugin],
  create: (ctx) => ({
    async invokePlugin() {
      await ctx.fetch('https://example.test/', { method: 'POST', body: 'text' });
      // @ts-expect-error a module defined with defineModule is lent the standard fetch: a function is no body for it
      await ctx.fetch('https://example.test/', { method: 'POST', body: source });
      // @ts-expect-error nor is a source read once
      await ctx.fetch('https://example.test/', { method: 'POST', body: source() });
      // @ts-expect-error retrying the standard fetch gives back the standard fetch: a function is still no body for it
      await retryingFetch(ctx.fetch)('https://example.test/', { method: 'POST', body: source });
      return { data: { value: 'ok' } };
    },
  }),
});

const streaming = defineFilesModule({
  kind: 'plugin',
  name: '@lf/streaming-fetch',
  credentials: [{ name: 'token', kind: 'static', fields: [{ name: 'token' }] }],
  plugins: [plugin],
  create: (ctx) => ({
    async invokePlugin() {
      const body: RequestBodySource = source;
      await ctx.fetch('https://example.test/', { method: 'POST', body });
      await ctx.fetch('https://example.test/', { method: 'POST', body: source() });
      await retryingFetch(ctx.fetch)('https://example.test/', { method: 'POST', body: source });
      return { data: { value: 'ok' } };
    },
  }),
});

describe('which fetch a module is lent', () => {
  test('both definitions are made', () => {
    expect([standard.name, streaming.name]).toEqual(['@lf/standard-fetch', '@lf/streaming-fetch']);
  });

  function counting() {
    const sent: unknown[] = [];
    const impl: typeof fetch = async (_input, init) => {
      sent.push(init?.body);
      return new Response('{}');
    };
    return { impl, sent };
  }

  test('the standard fetch refuses a function or a source read once by name, before anything is sent', async () => {
    const { impl, sent } = counting();
    const send: StreamingFetch = fetchWithoutStreamedBodies(impl);
    await expect(send('https://example.test/', { method: 'POST', body: source })).rejects.toThrow(STREAMED_BODY_REFUSED);
    await expect(send('https://example.test/', { method: 'POST', body: source() })).rejects.toThrow(STREAMED_BODY_REFUSED);
    expect(sent).toEqual([]);
    expect(STREAMED_BODY_REFUSED).toBe("this module's fetch cannot send a streamed body: define the module with defineFilesModule and build it as a component");
  });

  test('text, bytes, a stream the standard fetch takes and no body are sent as they are', async () => {
    const { impl, sent } = counting();
    const send = fetchWithoutStreamedBodies(impl);
    const bytes = new Uint8Array([1, 2]);
    await send('https://example.test/', { method: 'POST', body: 'text' });
    await send('https://example.test/', { method: 'POST', body: bytes });
    await send('https://example.test/');
    expect(sent).toEqual(['text', bytes, undefined]);
  });
});
