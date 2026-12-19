// `ctx.kv` over the handle a host lends a component for one call: values cross
// as JSON text, and what the handle refuses reaches the module as an Error.

import { PROTOCOL_VERSION } from 'engine-contracts';
import type { PluginDeclaration } from 'engine-contracts';

import { componentScopedAdapter } from '../component_entry';
import type { CallCtx } from '../component/state';
import { kvOverHandle } from '../component/state';
import { defineModule } from '../define';

const PAGE = 2;

function fakeHandle() {
  const store = new Map<string, string>();
  let refusal: string | undefined;
  let lastExpected: string | undefined;
  const guard = () => {
    if (refusal !== undefined) throw new Error(refusal);
  };
  const cx: CallCtx = {
    async get(key) {
      guard();
      return store.get(key);
    },
    async set(key, value) {
      guard();
      store.set(key, value);
    },
    async delete(key) {
      guard();
      store.delete(key);
    },
    async entries(prefix, after) {
      guard();
      const keys = [...store.keys()].filter((key) => key.startsWith(prefix));
      const start = after === undefined ? 0 : Number(after);
      const page = keys.slice(start, start + PAGE);
      const next = start + PAGE < keys.length ? String(start + PAGE) : undefined;
      return { entries: page.map((key) => ({ key, value: store.get(key) ?? '' })), next };
    },
    async compareAndSet(key, expected, value) {
      guard();
      lastExpected = expected;
      if (store.get(key) !== expected) return false;
      store.set(key, value);
      return true;
    },
  };
  return {
    cx,
    raw: (key: string) => store.get(key),
    get lastExpected() {
      return lastExpected;
    },
    refuseWith: (text: string) => {
      refusal = text;
    },
  };
}

test('kv over the handle reads, writes, lists across pages and compares', async () => {
  const fake = fakeHandle();
  const kv = kvOverHandle(fake.cx);
  await kv.set('a', { x: 1 });
  expect(await kv.get('a')).toEqual({ x: 1 });
  expect(await kv.get('missing')).toBeUndefined();
  await kv.set('u', undefined);
  expect(fake.raw('u')).toBe('null');
  for (const k of ['p/1', 'p/2', 'p/3', 'q/1', 'p/4']) await kv.set(k, k);
  expect((await kv.list('p/')).map((e) => e.key)).toEqual(['p/1', 'p/2', 'p/3', 'p/4']);
  expect(await kv.compareAndSet('n', undefined, 1)).toBe(true);
  expect(fake.lastExpected).toBeUndefined();
  expect(await kv.compareAndSet('n', 2, 3)).toBe(false);
  await kv.delete('n');
  expect(await kv.get('n')).toBeUndefined();
});

test('an error the handle throws reaches the module with the host text', async () => {
  const fake = fakeHandle();
  const kv = kvOverHandle(fake.cx);
  fake.refuseWith('module state is read only in a "describe" call');
  await expect(kv.set('a', 1)).rejects.toThrow('module state is read only in a "describe" call');
});

const SEEN: PluginDeclaration = {
  priced: false,
  signature: {
    name: 'seen',
    description: 'What the state holds under a key.',
    params: [],
    dataDependency: 'none',
    additions: {},
    effects: {},
    output: { kind: 'value', type: { kind: 'string' }, description: 'The value.' },
  },
};

test('a scoped component answers a call whose method reads ctx.kv from the lent handle', async () => {
  const fake = fakeHandle();
  await kvOverHandle(fake.cx).set('k', 'held');
  const definition = defineModule({
    kind: 'plugin',
    name: '@acme/remembering',
    credentials: [],
    plugins: [SEEN],
    create: (ctx) => ({
      async invokePlugin() {
        return { data: { value: await ctx.kv.get('k') } };
      },
    }),
  });
  const component = componentScopedAdapter(definition, { log: () => undefined });
  const envelope = JSON.stringify({ protocolVersion: PROTOCOL_VERSION, cacheScopeId: 's', method: 'invokePlugin', params: { name: 'seen', config: {}, extractedContext: {} } });
  expect(JSON.parse(await component.handle(fake.cx, 'local', envelope))).toEqual({ ok: true, result: { data: { value: 'held' } }, requests: 0 });
});

test('two calls in flight each read the handle their own call was lent', async () => {
  const [first, second] = [fakeHandle(), fakeHandle()];
  await kvOverHandle(first.cx).set('k', 'first');
  await kvOverHandle(second.cx).set('k', 'second');
  let open: () => void = () => undefined;
  const gate = new Promise<void>((resolve) => {
    open = resolve;
  });
  let started = 0;
  const definition = defineModule({
    kind: 'plugin',
    name: '@acme/interleaving',
    credentials: [],
    plugins: [SEEN],
    create: (ctx) => ({
      async invokePlugin() {
        started += 1;
        await gate;
        return { data: { value: await ctx.kv.get('k') } };
      },
    }),
  });
  const component = componentScopedAdapter(definition, { log: () => undefined });
  const envelope = JSON.stringify({ protocolVersion: PROTOCOL_VERSION, cacheScopeId: 's', method: 'invokePlugin', params: { name: 'seen', config: {}, extractedContext: {} } });
  const answers = [component.handle(first.cx, 'local', envelope), component.handle(second.cx, 'local', envelope)];
  while (started < 2) await new Promise((resolve) => setTimeout(resolve, 1));
  open();
  const values = (await Promise.all(answers)).map((answer) => JSON.parse(answer).result.data.value);
  expect(values).toEqual(['first', 'second']);
});
