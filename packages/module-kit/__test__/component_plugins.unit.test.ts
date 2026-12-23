// A module that offers functions answers through the same component entry as
// an adapter: its manifest names its functions, a call reaches its body, and
// what a component cannot lend is refused in the adapter's words.

import { PROTOCOL_VERSION } from 'engine-contracts';
import type { PluginDeclaration } from 'engine-contracts';

import { CALL_MEMBER, HOST_PART } from '../component/call';
import { componentAdapter } from '../component_entry';
import { defineModule } from '../define';

const SHOUT: PluginDeclaration = {
  priced: false,
  signature: {
    name: 'shout',
    description: 'The text in capitals.',
    params: [{ name: 'text', type: { kind: 'string' }, required: true, description: 'What to shout.' }],
    dataDependency: 'none',
    additions: {},
    effects: {},
    output: { kind: 'value', type: { kind: 'string' }, description: 'The text in capitals.' },
  },
};

const definition = defineModule({
  kind: 'plugin',
  name: '@acme/shouting',
  credentials: [],
  plugins: [SHOUT],
  create: (ctx) => ({
    async invokePlugin({ name, config }) {
      if (name === 'kv') await ctx.kv.get('anything');
      return { data: { value: String(config.text).toUpperCase() } };
    },
  }),
});

function envelope(method: string, params: Record<string, unknown> = {}) {
  return JSON.stringify({ protocolVersion: PROTOCOL_VERSION, cacheScopeId: 's', method, params });
}

const component = componentAdapter(definition, { log: () => undefined });

test('a plugin definition behind the entry answers manifest with its functions', async () => {
  const answer = JSON.parse(await component.handle('t', envelope('manifest')));
  expect(answer).toMatchObject({
    ok: true,
    result: { plugins: { package: '@acme/shouting', plugins: [{ name: 'shout' }] }, methods: expect.arrayContaining(['invokePlugin']) },
  });
});

test('a plugin definition behind the entry answers invokePlugin', async () => {
  const answer = JSON.parse(await component.handle('t', envelope('invokePlugin', { name: 'shout', config: { text: 'hi' }, extractedContext: {} })));
  expect(answer).toEqual({ ok: true, result: { data: { value: 'HI' } }, requests: 0 });
});

test('a function that asks for what a component cannot lend is refused in the adapter words', async () => {
  const answer = JSON.parse(await component.handle('t', envelope('invokePlugin', { name: 'kv', config: {}, extractedContext: {} })));
  expect(answer).toEqual({ ok: false, error: { code: 'adapter_error', message: '`kv` is not available to a WebAssembly module yet', retryable: true }, requests: 0 });
});

test('a model ask names the call it is made for, as the call lent it in its envelope, so a host can refuse an ask of a call that has ended', async () => {
  const asking = defineModule({
    kind: 'plugin',
    name: '@acme/asking',
    credentials: [],
    plugins: [SHOUT],
    create: (ctx) => ({
      async invokePlugin() {
        return { data: { value: await ctx.models.chat({ label: 'l', system: 's', userMessage: 'u' }) } };
      },
    }),
  });
  const asked: unknown[] = [];
  const lent = componentAdapter(asking, {
    log: () => undefined,
    models: async (request) => {
      asked.push(JSON.parse(request));
      return JSON.stringify({ text: 'named', cost: [] });
    },
  });
  const call = (host?: { call: string }) =>
    lent.handle('t', JSON.stringify({ protocolVersion: PROTOCOL_VERSION, cacheScopeId: 's', method: 'invokePlugin', params: { name: 'shout', config: {}, extractedContext: {} }, ...(host !== undefined ? { [HOST_PART]: host } : {}) }));
  expect(JSON.parse(await call({ call: 'call-7' }))).toMatchObject({ ok: true, result: { data: { value: 'named' } } });
  // A host that lends no call is asked as before.
  expect(JSON.parse(await call())).toMatchObject({ ok: true });
  expect(asked).toEqual([
    { label: 'l', system: 's', userMessage: 'u', [CALL_MEMBER]: 'call-7' },
    { label: 'l', system: 's', userMessage: 'u' },
  ]);
});
