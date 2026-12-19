// One dispatcher: a served module and a component entry answer the same
// envelope with the same answer, and a component's handle never throws.

import { Readable } from 'node:stream';

import { BASE_RUNTIME_CAPABILITIES, PROTOCOL_VERSION } from 'engine-contracts';
import type { Adapter } from 'module-runtime/adapter';

import type { IncomingMessage, ServerResponse } from 'node:http';

import { answerEnvelope, type EnvelopeHost } from '../answer_envelope';
import { componentAdapter } from '../component_entry';
import { defineModule } from '../define';
import { refusingFiles, refusingKv } from '../in_process';
import { retryingFetch } from '../retry_fetch';
import { createModuleProtocolHandler } from '../module_server';

const quietLog = { debug: () => undefined, info: () => undefined, warn: () => undefined, error: () => undefined };

const definition = defineModule({
  kind: 'adapter',
  name: '@lf/fake',
  manifest: { adapterType: 'fake', displayName: 'Fake', supportedTriggers: [], methods: [] },
  credentials: [],
  create: (ctx): Adapter => ({
    adapterType: 'fake',
    supportedTriggers: [],
    runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
    listEntryPoints: async () => [],
    describe: async (typeId: string) => {
      if (typeId === 'boom') throw new Error('the provider fell over');
      if (typeId === 'kv') await ctx.kv.get('anything');
      if (typeId === 'identities') await ctx.identities.list();
      if (typeId === 'pluginAnswers') await ctx.host.invalidatePluginAnswers({ plugin: 'p' });
      return null;
    },
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async () => null,
    getRelated: async () => [],
    createRecord: async () => {
      throw new Error('read-only');
    },
    updateRecord: async () => {
      throw new Error('read-only');
    },
    deleteRecord: async () => {
      throw new Error('read-only');
    },
  }),
});

function envelope(method: string, params: Record<string, unknown> = {}) {
  return { protocolVersion: PROTOCOL_VERSION, cacheScopeId: 's', method, params };
}

async function served(body: unknown): Promise<unknown> {
  const handler = createModuleProtocolHandler({ definition, log: quietLog, files: refusingFiles('no files'), kvFor: () => refusingKv('no kv') });
  const req = Object.assign(Readable.from([JSON.stringify(body)]), { headers: {} });
  let payload = '';
  const res = { writeHead: () => undefined, end: (text: string) => void (payload = text) };
  await handler(Object.assign(req, {}) as unknown as IncomingMessage, res as unknown as ServerResponse);
  return JSON.parse(payload);
}

const host: EnvelopeHost = { fetch, log: quietLog, files: refusingFiles('no files'), kv: refusingKv('no kv') };

test('the served module and answerEnvelope give the same answer', async () => {
  const cases = [envelope('manifest'), envelope('describe', { typeId: 'T' }), envelope('describe', { typeId: 'boom' }), envelope('noSuchMethod')];
  for (const sent of cases) {
    const direct = await answerEnvelope(definition, { tenant: 't', envelope: sent }, host);
    expect(direct.body).toEqual(await served(sent));
  }
  const unknown = await answerEnvelope(definition, { tenant: 't', envelope: envelope('noSuchMethod') }, host);
  expect(unknown.body).toMatchObject({ ok: false, error: { code: 'method_not_implemented' } });
  const thrown = await answerEnvelope(definition, { tenant: 't', envelope: envelope('describe', { typeId: 'boom' }) }, host);
  expect(thrown.body).toEqual({ ok: false, error: { code: 'adapter_error', message: 'the provider fell over', retryable: true }, requests: 0 });
});

test('a component entry answers as the served module does', async () => {
  const component = componentAdapter(definition, { log: () => undefined });
  for (const sent of [envelope('manifest'), envelope('describe', { typeId: 'T' }), envelope('describe', { typeId: 'boom' }), envelope('noSuchMethod')]) {
    expect(JSON.parse(await component.handle('t', JSON.stringify(sent)))).toEqual(await served(sent));
  }
});

test('a component entry refuses kv by name', async () => {
  const component = componentAdapter(definition, { log: () => undefined });
  const answer = JSON.parse(await component.handle('t', JSON.stringify(envelope('describe', { typeId: 'kv' }))));
  expect(answer).toEqual({ ok: false, error: { code: 'adapter_error', message: '`kv` is not available to a WebAssembly module yet', retryable: true }, requests: 0 });
});

test.each([
  ['identities', 'identities'],
  ['pluginAnswers', 'host.invalidatePluginAnswers'],
])('a component entry refuses %s by the name its author writes', async (typeId, written) => {
  const component = componentAdapter(definition, { log: () => undefined });
  const answer = JSON.parse(await component.handle('t', JSON.stringify(envelope('describe', { typeId }))));
  expect(answer).toMatchObject({ ok: false, error: { message: `\`${written}\` is not available to a WebAssembly module yet` } });
});

test('a component entry answers a malformed envelope as an error, not a throw', async () => {
  const component = componentAdapter(definition, { log: () => undefined });
  for (const sent of ['not json at all', '{"method": 3}', 'null']) {
    const answer = JSON.parse(await component.handle('t', sent));
    expect(answer).toMatchObject({ ok: false, error: { code: 'bad_request', retryable: false } });
  }
});

test('a component entry logs through the host import', async () => {
  const lines: string[] = [];
  const logging = defineModule({ ...definition, create: (ctx) => ({ ...definition.create(ctx), listEntryPoints: async () => (ctx.log.warn('careful', { a: 1 }), []) }) });
  const component = componentAdapter(logging, { log: (level, message) => void lines.push(`${level}: ${message}`) });
  await component.handle('t', JSON.stringify(envelope('listEntryPoints')));
  expect(lines).toEqual(['warn: careful {"a":1}']);
});

test('a component entry reads the base URL its host lends on each call', async () => {
  const seen: Array<string | undefined> = [];
  const reading = defineModule({ ...definition, create: (ctx) => ({ ...definition.create(ctx), listEntryPoints: async () => (seen.push(ctx.config.baseUrlOverride), []) }) });
  let lent: string | undefined;
  const component = componentAdapter(reading, { log: () => undefined, baseUrlOverride: () => lent });
  await component.handle('t', JSON.stringify(envelope('listEntryPoints')));
  lent = 'http://127.0.0.1:5123/airtable';
  await component.handle('t', JSON.stringify(envelope('listEntryPoints')));
  expect(seen).toEqual([undefined, 'http://127.0.0.1:5123/airtable']);
});

test('a host part that names the call is the host\'s whole word on the base URL: the import is not asked', async () => {
  const seen: Array<string | undefined> = [];
  const reading = defineModule({ ...definition, create: (ctx) => ({ ...definition.create(ctx), listEntryPoints: async () => (seen.push(ctx.config.baseUrlOverride), []) }) });
  const asked = vi_never();
  const component = componentAdapter(reading, { log: () => undefined, baseUrlOverride: () => asked() });
  await component.handle('t', JSON.stringify({ lfHost: { call: '0' }, ...envelope('listEntryPoints') }));
  await component.handle('t', JSON.stringify({ lfHost: { call: '1', baseUrlOverride: 'http://127.0.0.1:2/part' }, ...envelope('listEntryPoints') }));
  expect(seen).toEqual([undefined, 'http://127.0.0.1:2/part']);
});

function vi_never(): () => never {
  return () => {
    throw new Error('the host import was asked');
  };
}

// A module whose `describe` sends the requests its type id names, to the provider or to the host's own address.
const PROVIDER = 'https://api.example.com/things';
const DOOR = { url: 'http://127.0.0.1:7777/api/limits', ticket: 't-1' };

const sending = defineModule({
  ...definition,
  create: (ctx) => ({
    ...definition.create(ctx),
    describe: async (typeId: string) => {
      const retrying = retryingFetch(ctx.fetch, { sleep: async () => undefined, random: () => 0 });
      if (typeId === 'two') {
        await ctx.fetch(PROVIDER);
        await ctx.fetch(PROVIDER);
      }
      if (typeId === 'retried') await retrying(PROVIDER);
      if (typeId === 'own') await ctx.fetch(DOOR.url);
      if (typeId === 'fails') {
        await ctx.fetch(PROVIDER);
        throw new Error('the provider fell over');
      }
      return null;
    },
  }),
});

function fetching(statuses: number[] = []) {
  const sent: string[] = [];
  const impl: typeof fetch = async (input, init) => {
    const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
    sent.push(url);
    if (url === DOOR.url) {
      const question: Record<string, unknown> = JSON.parse(String(init?.body ?? '{}'));
      return Response.json(question.op === 'acquire' ? { outcome: 'granted', permit: 'p' } : {});
    }
    return new Response('{}', { status: statuses.shift() ?? 200 });
  };
  return { impl, sent };
}

async function requestsOf(typeId: string, options: { door: boolean; statuses?: number[] }) {
  const { impl, sent } = fetching(options.statuses);
  const sentEnvelope = { ...envelope('describe', { typeId }), ...(options.door ? { hostLimits: DOOR } : {}) };
  const answer = await answerEnvelope(sending, { tenant: 't', envelope: sentEnvelope }, { ...host, fetch: impl });
  return { body: answer.body, providerRequests: sent.filter((url) => url === PROVIDER).length };
}

test.each([true, false])('an answer states the requests its fetches made, retries included (door: %s)', async (door) => {
  const two = await requestsOf('two', { door });
  expect(two.body).toMatchObject({ ok: true, requests: 2 });
  const retried = await requestsOf('retried', { door, statuses: [503, 503] });
  expect(retried.providerRequests).toBe(3);
  expect(retried.body).toMatchObject({ ok: true, requests: 3 });
  expect((await requestsOf('T', { door })).body).toMatchObject({ ok: true, requests: 0 });
});

test.each([true, false])('a failed call states its requests too (door: %s)', async (door) => {
  const failed = await requestsOf('fails', { door });
  expect(failed.body).toMatchObject({ ok: false, error: { message: 'the provider fell over' }, requests: 1 });
});

test('a call that sent two requests and then failed to construct states both', async () => {
  const constructing = defineModule({
    ...definition,
    create: (ctx) => {
      void ctx.fetch(PROVIDER);
      void ctx.fetch(PROVIDER);
      throw new Error('the module could not be built');
    },
  });
  const { impl } = fetching();
  const answer = await answerEnvelope(constructing, { tenant: 't', envelope: envelope('describe', { typeId: 'T' }) }, { ...host, fetch: impl });
  expect(answer.body).toMatchObject({ ok: false, error: { message: 'the module could not be built' }, requests: 2 });
});

test('a fetch to the host\'s own address is not counted', async () => {
  const own = await requestsOf('own', { door: true });
  expect(own.body).toMatchObject({ ok: true, requests: 0 });
});
