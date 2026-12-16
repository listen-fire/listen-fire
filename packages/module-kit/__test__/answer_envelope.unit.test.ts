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
  expect(thrown.body).toEqual({ ok: false, error: { code: 'adapter_error', message: 'the provider fell over', retryable: true } });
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
  expect(answer).toEqual({ ok: false, error: { code: 'adapter_error', message: '`kv` is not available to a WebAssembly module yet', retryable: true } });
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
