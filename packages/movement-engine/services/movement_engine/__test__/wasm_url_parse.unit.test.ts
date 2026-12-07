// The WASM engine parses URLs itself, as the native one does
// (crates/movement-engine/src/url_parts.rs), and gives the URL answers
// crates/movement-engine/tests/env/fixture.json froze, whatever this Node's
// own `new URL` says. URL.HOST is how a run reaches the parser, so each
// fixture text it parses as written is read through it, in one run on the
// committed artifact; its `hostname`, unless it carries a user, is the answer.

import { readFileSync } from 'node:fs';
import path from 'node:path';

import { mockCatalogSnapshot } from 'movement-lang';

import { tenantIdOf } from 'engine-contracts';
import { positionData } from 'engine-contracts/catalog';
import { containerAssociation, type Adapter } from '../../translation_graph/adapter';
import { credentialIdsFor, makeTestHost } from '../test_host';
import { runFailureCause, runMovement } from '../../../public/movement-engine';

interface RecordedUrl {
  hostname: string;
  username: string;
}

const fixture: Array<{ request: { op: string; text?: string }; answer: RecordedUrl | null }> = JSON.parse(
  readFileSync(path.join(__dirname, '../../../../../crates/movement-engine/tests/env/fixture.json'), 'utf8'),
);

// URL.HOST trims a text and assumes `http://` where it has no `://`, so only
// a text it leaves alone reaches the parser as the fixture asked it.
const asWritten = fixture.flatMap(({ request, answer }) =>
  request.op === 'url_parse' && request.text !== undefined && request.text.includes('://') && request.text.trim() === request.text
    ? [{ text: request.text, host: answer !== null && answer.hostname !== '' && answer.username === '' ? answer.hostname : null }]
    : [],
);

const catalog = mockCatalogSnapshot({
  adapters: {
    email: {
      constructionArgs: [{ name: 'credentials', kind: 'credential', required: true }],
      schema: { positions: { message: { properties: { texts: { kind: 'list', of: 'text' } }, edges: {} } }, collections: {}, writableRoots: {} },
    },
  },
  credentials: { inbox_login: { adapters: ['email'] } },
});

const adapter: Adapter = {
  adapterType: 'email',
  supportedTriggers: [],
  runtimeCapabilities: () => ({ traversal: { incoming: false, edgeProperties: false }, resources: false }),
  listEntryPoints: async () => [],
  describe: async () => null,
  resolveEntity: async () => ({ candidates: [] }),
  getFieldValue: async (input) => {
    const data = positionData(input.position);
    return typeof data === 'object' && data !== null ? Reflect.get(data, input.fieldId) : undefined;
  },
  getRelated: async () => [],
  createRecord: async () => ({ adapterType: 'email', externalId: 'r1', data: {} }),
  updateRecord: async (input) => ({ adapterType: 'email', externalId: input.externalId, data: {}, association: containerAssociation(input) }),
  deleteRecord: async () => ({}),
};

// A run hands back no value, so the hosts leave it in its failure.
const SOURCE = [
  'import { email } from adapters',
  'import { inbox_login } from credentials',
  'inbox = connect email using inbox_login',
  '',
  'function m(msg: <inbox-[:message]->>) {',
  '  hosts = map(msg.`texts`, (text) => Url.host(text))',
  '  fail(Json.stringify(hosts))',
  '}',
].join('\n');

async function hostsOf(texts: string[]): Promise<unknown> {
  try {
    await runMovement({
      source: SOURCE,
      movementName: 'm',
      event: { pipelineInputId: 'p', adapterType: 'email', triggerType: 'webhook', payload: { texts } },
      teamId: tenantIdOf('00000000-0000-0000-0000-0000000000a1'),
      catalog,
      credentialIds: credentialIdsFor(catalog, (name) => `cred-${name}`),
      host: makeTestHost({ adapters: { resolve: () => adapter } }),
    });
  } catch (error) {
    const message = String(runFailureCause(error) ?? error);
    const json = message.slice(message.indexOf('['));
    return JSON.parse(json);
  }
  throw new Error('the run was to fail with its hosts');
}

describe("the WASM engine's URL parser", () => {
  it("gives the fixture's frozen answers", async () => {
    expect(asWritten.length).toBeGreaterThan(1000);
    const hosts = await hostsOf(asWritten.map(({ text }) => text));
    expect(asWritten.map(({ text }, i) => ({ text, host: Array.isArray(hosts) ? hosts[i] : hosts }))).toEqual(asWritten);
  });
});
