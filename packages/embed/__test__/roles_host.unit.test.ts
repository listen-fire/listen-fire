// The role modules a Node product gives `createEmbeddedHost` beside its adapter and plugin modules: each fills
// the engine's part for its role, one module in each role, and never beside the product's own object for the
// same part. A run that asks a model when nothing fills the models role fails in listen-fire's words.

import type { ModuleLog } from 'module-kit';
import type { RoleComponent } from 'module-kit/component_role_host';

import { MODELS_ROLE_EMPTY, createEmbeddedHost, memoryEmbeddedHostStore, memoryFileStore, packagedRole, type EmbeddedHostOptions } from '..';

jest.setTimeout(180_000);

const SILENT: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

/** A role module of `role` that answers each call by `answer`, and keeps what it was asked. */
function stubRole(role: RoleComponent['role'], written: string, answer: (method: string, params: Record<string, unknown>) => unknown = () => ({})): RoleComponent & { asked: string[] } {
  const asked: string[] = [];
  return {
    role,
    package: written,
    manifest: { protocolVersion: 2, protocolMinor: 0, name: written, kind: 'core', slot: role, methods: [] },
    asked,
    handle: async () => {
      throw new Error('the stub answers calls, not envelopes');
    },
    call: async (method, params) => {
      asked.push(method);
      return answer(method, params);
    },
  };
}

const NAMED = `node Named: "the company a text names" {
  Name: <text> "the company's name"
}

function welcome(run: <manual-[:Invocations]->>) {
  name = extractOne(["Acme Ltd writes"], Named)?.Name ?? ""
  if (name != "Acme") { fail("named \${name}") }
}

listen to manual-[:Invocations]-> fire welcome
`;

async function runOnce(options: Partial<EmbeddedHostOptions>) {
  const store = memoryEmbeddedHostStore();
  const host = createEmbeddedHost({ modules: [], moduleHost: () => ({ log: SILENT }), ...options, store });
  expect(await host.save('acme', { name: 'welcome', source: NAMED })).toEqual({ saved: true, listens: 1 });
  const [ran] = await host.run('acme', { program: 'welcome' });
  if (ran === undefined) throw new Error('nothing ran');
  return { outcome: ran.outcome, total: (await store.runs.get(ran.runId))?.spentMicrodollars };
}

const answersAcme = () => ({ text: '{"record":{"Name":{"value":"Acme","evidence":{"item":0,"quote":"Acme"}}}}', usage: { inputTokens: 10, outputTokens: 5 }, cost: [{ microdollars: 7, label: 'model:claude-sonnet-5' }] });

test("a models role answers the run's extraction, and the run is charged what it cost", async () => {
  const models = stubRole('models', 'models=@acme/models', answersAcme);
  const { outcome, total } = await runOnce({ modules: [packagedRole(models)] });
  expect(outcome).toEqual({ ok: true, parked: false, writes: [], spentMicrodollars: 7 });
  expect(total).toBe(7);
  expect(models.asked).toEqual(['models.call']);
});

test("a run that asks a model when nothing fills the models role fails in listen-fire's words", async () => {
  const { outcome } = await runOnce({});
  expect(outcome).toEqual({ ok: false, error: expect.stringContaining(MODELS_ROLE_EMPTY) });
});

describe('a role module beside the engine part it fills is refused', () => {
  const models = packagedRole(stubRole('models', 'models=@acme/models'));
  const judge = packagedRole(stubRole('judge', 'judge=@acme/judge'));
  const files = packagedRole(stubRole('files', 'files=@acme/files'));
  it.each([
    ['models', { modules: [models], engine: { llm: { extractCall: { call: async () => Promise.reject(new Error('not asked')) } } } }, 'createEmbeddedHost was given models=@acme/models and engine.llm.extractCall: pass one of them'],
    ['judge', { modules: [judge], engine: { llm: { arbitrateEntities: async () => ({ index: null, cost: [] }) } } }, 'createEmbeddedHost was given judge=@acme/judge and engine.llm.arbitrateEntities: pass one of them'],
    ['files', { modules: [files], fileStore: memoryFileStore() }, 'createEmbeddedHost was given files=@acme/files and fileStore: pass one of them'],
  ] satisfies Array<[string, EmbeddedHostOptions, string]>)('the %s role', (_role, options, refusal) => {
    expect(() => createEmbeddedHost(options)).toThrow(refusal);
  });
});

test('two modules of one role are refused', () => {
  const first = packagedRole(stubRole('models', 'models=@acme/one'));
  const second = packagedRole(stubRole('models', 'models=@acme/two'));
  expect(() => createEmbeddedHost({ modules: [first, second] })).toThrow(
    'createEmbeddedHost was given two modules that fill the models role, models=@acme/one and models=@acme/two: a host runs one module in each role. Keep one of them.',
  );
});
