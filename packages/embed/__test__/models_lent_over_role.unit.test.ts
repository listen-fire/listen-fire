// A Node product that fills its models role with a module and lends that role to the components that
// declare `models` (`moduleHost.models`): the ask a component makes during a step is answered by the
// models role and charged to the run once, on the call's own answer, as listen-fire charges it.

import { readFileSync } from 'node:fs';
import path from 'node:path';

import { loadModuleBytes } from 'module-kit/component_host';
import type { RoleComponent } from 'module-kit/component_role_host';
import type { ModuleLog } from 'module-kit';

import { createEmbeddedHost } from '..';
import { hostModelsOverRole } from '../roles';

jest.setTimeout(180_000);

const ASKER_WASM = path.resolve(__dirname, '../../../apps/cli/src/__test__/model_asker/asker.wasm');
const SILENT: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

/** A models role module that answers every `models.call` with `text`, spending 7 microdollars. */
function fakeModelsRole(): RoleComponent & { asked: Array<{ method: string; params: Record<string, unknown> }> } {
  const asked: Array<{ method: string; params: Record<string, unknown> }> = [];
  return {
    role: 'models',
    package: 'models=@acme/models',
    manifest: { protocolVersion: 2, protocolMinor: 0, name: 'acme_models', kind: 'core', slot: 'models', methods: [] },
    asked,
    handle: async () => {
      throw new Error('the fake answers calls, not envelopes');
    },
    call: async (method, params) => {
      asked.push({ method, params });
      return { text: `${String(params.userMessage)}, named`, usage: { inputTokens: 3, outputTokens: 2 }, cost: [{ microdollars: 7, label: 'model:claude-sonnet-5' }] };
    },
  };
}

const NAMER = `import { \`@acme/asker\` as asker } from plugins

function name(run: <manual-[:Invocations]->>) {
  named = asker.nameIt("Vireo")
  if (named != "Vireo, named") { fail("the models role was not asked") }
}

listen to manual-[:Invocations]-> fire name
`;

test("a component's model ask, lent the product's models role, is answered by it and charged to the run once", async () => {
  const role = fakeModelsRole();
  const asker = await loadModuleBytes(new Uint8Array(readFileSync(ASKER_WASM)), {
    name: 'asker',
    shown: 'asker.wasm',
    reaches: [],
    declared: { package: '@acme/asker', capabilities: ['models'] },
    moduleHost: { models: hostModelsOverRole(role) },
  });
  if (asker.kind !== 'plugin') throw new Error(`asker loaded as ${asker.kind}`);
  const host = createEmbeddedHost({ modules: [{ plugin: asker, package: '@acme/asker' }], moduleHost: () => ({ log: SILENT }) });
  expect(await host.save('acme', { name: 'name', source: NAMER })).toEqual({ saved: true, listens: 1 });
  const [ran, ...more] = await host.run('acme', { program: 'name' });
  expect(more).toEqual([]);
  expect(ran?.outcome).toMatchObject({ ok: true, spentMicrodollars: 7 });
  expect(role.asked.map(({ method }) => method)).toEqual(['models.call']);
  expect(role.asked[0]?.params).toMatchObject({ label: 'asker.name-it', userMessage: 'Vireo', model: 'claude-sonnet-5' });
});

const TWICE = `import { \`@acme/asker\` as asker } from plugins

function twice(run: <manual-[:Invocations]->>) {
  named = asker.askTwice("Vireo")
  if (named != "Vireo, named / Vireo, named") { fail("the models role was not asked twice") }
}

listen to manual-[:Invocations]-> fire twice
`;

test('wired as documented, the models role charges each of two asks in one call to the run once, through the call\'s answer', async () => {
  const role = fakeModelsRole();
  const asker = await loadModuleBytes(new Uint8Array(readFileSync(ASKER_WASM)), {
    name: 'asker',
    shown: 'asker.wasm',
    reaches: [],
    declared: { package: '@acme/asker', capabilities: ['models'] },
    moduleHost: { models: hostModelsOverRole(role) },
  });
  if (asker.kind !== 'plugin') throw new Error(`asker loaded as ${asker.kind}`);
  const host = createEmbeddedHost({ modules: [{ plugin: asker, package: '@acme/asker' }], moduleHost: () => ({ log: SILENT }) });
  expect(await host.save('acme', { name: 'twice', source: TWICE })).toEqual({ saved: true, listens: 1 });
  const [ran] = await host.run('acme', { program: 'twice' });
  expect(ran?.outcome).toMatchObject({ ok: true, spentMicrodollars: 14 });
  expect(role.asked.map(({ method }) => method)).toEqual(['models.call', 'models.call']);
});
