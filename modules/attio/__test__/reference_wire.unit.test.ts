// A single valued record reference, driven over the module's wire: the
// envelope a host sends (`getRelated`) answered by the module built for it,
// over a fake Attio reached through fetch. What comes back is what the engine
// counts against the edge's declared `one`: every active entry, so two fail
// the run by name and none is none.

import { PROTOCOL_VERSION } from 'engine-contracts';
import { answerEnvelope, type EnvelopeHost } from 'module-kit/answer_envelope';
import { refusingFiles, refusingKv } from 'module-kit/in_process';
import { makeStablePosition } from 'movement-engine/public/catalog';

import { attioModule } from '../index';

const quietLog = { debug: () => undefined, info: () => undefined, warn: () => undefined, error: () => undefined };
const BASE = 'https://attio.wire.test';
const WS = 'ws-1';

const object = (id: string, plural: string, singular: string) => ({ id: { workspace_id: WS, object_id: id }, plural_noun: plural, singular_noun: singular, api_slug: id });
const companyAttribute = {
  id: { workspace_id: WS, object_id: 'people', attribute_id: 'a-company' },
  api_slug: 'company',
  title: 'Company',
  description: null,
  type: 'record-reference',
  is_multiselect: false,
  is_unique: false,
  is_required: false,
  is_writable: true,
  is_system_attribute: false,
  relationship: null,
  config: { record_reference: { allowed_object_ids: ['companies'] } },
};

/** Attio as the module reads it: two objects, People's one reference, and
 *  any company by id. */
async function fakeAttio(input: RequestInfo | URL): Promise<Response> {
  const path = new URL(String(input instanceof Request ? input.url : input)).pathname;
  const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200, headers: { 'content-type': 'application/json' } });
  if (path === '/v2/objects') return json({ data: [object('people', 'People', 'Person'), object('companies', 'Companies', 'Company')] });
  if (path === '/v2/lists') return json({ data: [] });
  if (path === '/v2/objects/people/attributes') return json({ data: [companyAttribute] });
  if (path.endsWith('/attributes')) return json({ data: [] });
  const record = /^\/v2\/objects\/companies\/records\/([^/]+)$/.exec(path);
  if (record) return json({ data: { id: { workspace_id: WS, object_id: 'companies', record_id: record[1] }, values: {} } });
  return new Response(JSON.stringify({ message: `no route ${path}` }), { status: 404 });
}

const host: EnvelopeHost = { fetch: fakeAttio as typeof fetch, log: quietLog, files: refusingFiles('no files'), kv: refusingKv('no kv') };

const entry = (id: string, until: string | null) => ({ target_object: 'companies', target_record_id: id, active_from: '2026-01-01T00:00:00.000Z', active_until: until });

/** The record ids the wire answers for a person's `company`. */
async function overTheWire(tenant: string, value: unknown): Promise<string[]> {
  const position = makeStablePosition({ adapterType: 'attio', recordType: 'People', recordId: 'person-1', data: { company: value } });
  const answer = await answerEnvelope(
    attioModule,
    {
      tenant,
      envelope: {
        protocolVersion: PROTOCOL_VERSION,
        cacheScopeId: `scope-${tenant}`,
        method: 'getRelated',
        params: { position, fieldId: 'Company', direction: 'outgoing' },
        credential: { name: 'attio_token', fields: { accessToken: 'tok', baseUrl: BASE } },
      },
    },
    host,
  );
  const body = answer.body as { ok: boolean; result?: Array<{ position: { identity: { recordId?: string } } }>; error?: unknown };
  if (!body.ok) throw new Error(`the wire answered an error: ${JSON.stringify(body.error)}`);
  return (body.result ?? []).map((r) => r.position.identity.recordId ?? '?');
}

const originalFetch = global.fetch;
beforeAll(() => {
  global.fetch = fakeAttio as typeof fetch;
});
afterAll(() => {
  global.fetch = originalFetch;
});

describe('a single valued record reference over the wire answers its active entries', () => {
  it('one active entry answers one record', async () => {
    expect(await overTheWire('wire-one', [entry('comp-1', null)])).toEqual(['comp-1']);
  });

  it('an active entry beside a historic one answers the active one', async () => {
    expect(await overTheWire('wire-hist', [entry('comp-old', '2026-06-01T00:00:00.000Z'), entry('comp-now', null)])).toEqual(['comp-now']);
  });

  it('no entry answers none', async () => {
    expect(await overTheWire('wire-none', [])).toEqual([]);
  });

  it('two active entries answer two, so the engine fails the run naming the edge', async () => {
    expect(await overTheWire('wire-two', [entry('comp-1', null), entry('comp-2', null)])).toEqual(['comp-1', 'comp-2']);
  });

  // Attio lets a value be scheduled to end: until then it holds.
  it('an entry whose active_until is still to come is active now', async () => {
    expect(await overTheWire('wire-future', [entry('comp-1', '2999-01-01T00:00:00.000Z')])).toEqual(['comp-1']);
  });

  it('an entry whose active_until has passed is not', async () => {
    expect(await overTheWire('wire-past', [entry('comp-1', '2000-01-01T00:00:00.000Z')])).toEqual([]);
  });
});

// A scheduled replacement: A ends at T and B starts at T. Exactly one holds at
// every instant, so an edge that holds exactly one never sees two.
describe('a scheduled replacement holds exactly one entry at every instant', () => {
  const T = '2026-06-01T12:00:00.000Z';
  const replaced = [
    { target_object: 'companies', target_record_id: 'comp-A', active_from: '2026-01-01T00:00:00.000Z', active_until: T },
    { target_object: 'companies', target_record_id: 'comp-B', active_from: T, active_until: null },
  ];
  afterEach(() => jest.useRealTimers());

  it.each([
    ['one second before T', -1000, 'comp-A'],
    ['at T', 0, 'comp-B'],
    ['one second after T', 1000, 'comp-B'],
  ])('%s', async (label, offset, expected) => {
    jest.useFakeTimers({ now: Date.parse(T) + offset, doNotFake: ['nextTick', 'setImmediate', 'setTimeout', 'setInterval', 'queueMicrotask'] });
    expect(await overTheWire(`wire-sched-${label}`, replaced)).toEqual([expected]);
  });

  it('an entry that has not started is not active', async () => {
    expect(await overTheWire('wire-notyet', [{ ...entry('comp-1', null), active_from: '2999-01-01T00:00:00.000Z' }])).toEqual([]);
  });
});
