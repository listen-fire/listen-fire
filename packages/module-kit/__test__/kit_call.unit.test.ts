// The module test kit's label of a module call, on the served module's side:
// a labelled call's requests carry its label through `ctx.fetch` and the
// global `fetch`, an unlabelled call's carry none, two calls at once keep
// their own, and the global `fetch` is left alone until a labelled call comes.
// The tests run in order: the first sees the global `fetch` before any label.

import { Readable } from 'node:stream';

import { PROTOCOL_VERSION } from 'engine-contracts';
import type { PluginDeclaration } from 'engine-contracts';

import type { IncomingMessage, ServerResponse } from 'node:http';

import { defineModule } from '../define';
import { refusingFiles, refusingKv } from '../in_process';
import { KIT_CALL_HEADER } from '../kit_call';
import { createModuleProtocolHandler } from '../module_server';

const FETCHES: PluginDeclaration = {
  priced: false,
  signature: {
    name: 'fetches',
    description: 'Fetch the vendor once through ctx.fetch and once through the global fetch.',
    params: [],
    dataDependency: 'none',
    additions: {},
    effects: {},
    output: { kind: 'value', type: { kind: 'string' } },
  },
};

/** What reached the vendor: the address, and the label it carried. */
const sent: Array<{ url: string; label: string | null }> = [];

function vendor(): typeof fetch {
  return async (input, init) => {
    sent.push({ url: String(input), label: new Headers(init?.headers).get(KIT_CALL_HEADER) });
    // Each request waits, so two calls started together interleave.
    await new Promise((done) => setTimeout(done, 5));
    return new Response('{}');
  };
}

const definition = defineModule({
  kind: 'plugin',
  name: '@lf/fetches',
  credentials: [],
  plugins: [FETCHES],
  create: (ctx) => ({
    invokePlugin: async () => {
      await ctx.fetch('https://vendor.test/through-ctx', { headers: { accept: 'application/json' } });
      await fetch('https://vendor.test/through-global');
      return { text: 'done' };
    },
  }),
});

const handler = createModuleProtocolHandler({
  definition,
  log: { debug: () => undefined, info: () => undefined, warn: () => undefined, error: () => undefined },
  fetch: vendor(),
  files: refusingFiles('no files'),
  kvFor: () => refusingKv('no kv'),
});

async function call(label?: string): Promise<Record<string, unknown>> {
  const envelope = { protocolVersion: PROTOCOL_VERSION, cacheScopeId: 's', method: 'invokePlugin', params: { name: 'fetches', config: {}, extractedContext: {} } };
  const req = Object.assign(Readable.from([JSON.stringify(envelope)]), {
    headers: label === undefined ? {} : { [KIT_CALL_HEADER]: label },
  }) as unknown as IncomingMessage;
  let payload = '';
  const res = { writeHead: () => undefined, end: (body: string) => void (payload = body) } as unknown as ServerResponse;
  await handler(req, res);
  return JSON.parse(payload);
}

const unlabelledGlobal = vendor();

beforeAll(() => {
  globalThis.fetch = unlabelledGlobal;
});

beforeEach(() => {
  sent.length = 0;
});

test('an unlabelled call sends no label and leaves the global fetch as it was', async () => {
  expect((await call()).ok).toBe(true);
  expect(sent).toEqual([
    { url: 'https://vendor.test/through-ctx', label: null },
    { url: 'https://vendor.test/through-global', label: null },
  ]);
  expect(globalThis.fetch).toBe(unlabelledGlobal);
});

test("a labelled call's requests carry its label, through ctx.fetch and the global fetch", async () => {
  expect((await call('17 invokePlugin')).ok).toBe(true);
  expect(sent).toEqual([
    { url: 'https://vendor.test/through-ctx', label: '17 invokePlugin' },
    { url: 'https://vendor.test/through-global', label: '17 invokePlugin' },
  ]);
  expect(globalThis.fetch).not.toBe(unlabelledGlobal);
});

test('two calls at once keep their own labels, and an unlabelled call beside them sends none', async () => {
  const answers = await Promise.all([call('1 invokePlugin'), call('2 invokePlugin'), call()]);
  expect(answers.map((answer) => answer.ok)).toEqual([true, true, true]);
  const labels = sent.map((request) => request.label);
  // Interleaved: each call's second request went out after the others' first.
  expect(labels.slice(0, 3).sort()).toEqual(['1 invokePlugin', '2 invokePlugin', null].sort());
  for (const label of ['1 invokePlugin', '2 invokePlugin', null]) {
    expect(sent.filter((request) => request.label === label).map((request) => request.url)).toEqual(['https://vendor.test/through-ctx', 'https://vendor.test/through-global']);
  }
});
