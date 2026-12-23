// A component that declares `models`, loaded by the Node host: its asks reach
// the embedder's models (`moduleHost.models`), told which module asked, and each
// answer's cost rides the call's own answer, as in listen-fire. The host's door
// refuses an ask past the budget it carries in listen-fire's words, without
// asking the embedder's models. The fixture is the plugin listen-fire's own tests
// build (apps/cli/src/__test__/model_asker), run through its component entry.

import path from 'node:path';

import { PROTOCOL_VERSION, type HostModelRequestShape } from 'engine-contracts';

import { loadComponent, type HostModels } from '../component_host';
import { moduleContext, noCredential, refusingFiles, refusingKv } from '../in_process';

jest.setTimeout(180_000);

const FIXTURES = path.resolve(__dirname, '../../../apps/cli/src/__test__/model_asker');
const ASKER = path.join(FIXTURES, 'asker.wasm');
const UNDECLARED = path.join(FIXTURES, 'undeclared.wasm');

const quiet = () => undefined;
const ctx = moduleContext({
  tenant: 't',
  credential: noCredential('no credential here'),
  log: { debug: quiet, info: quiet, warn: quiet, error: quiet },
  files: refusingFiles('no files here'),
  kv: refusingKv('no kv here'),
  validateResults: true,
});

const BUDGET_SPENT = "this run's cost budget is spent: the priced call was refused before it started";

function nameIt(extra: Record<string, unknown> = {}) {
  return {
    envelope: { protocolVersion: PROTOCOL_VERSION, method: 'invokePlugin', cacheScopeId: 's', params: { name: 'name-it', config: { name: 'Vireo' }, extractedContext: {} }, ...extra },
    method: 'invokePlugin',
  };
}

function keeping(answer: Awaited<ReturnType<HostModels>>) {
  const seen: Array<{ request: HostModelRequestShape; asking: { module: string } }> = [];
  const models: HostModels = async (request, asking) => {
    seen.push({ request, asking });
    return answer;
  };
  return { seen, models };
}

test("a component that declares models asks the embedder's models, and the answer's cost rides the call", async () => {
  const { seen, models } = keeping({ text: 'Vireo, named', cost: [{ microdollars: 7, label: 'fake/model' }] });
  const asker = await loadComponent(ASKER, { declared: { package: '@acme/asker', capabilities: ['models'] }, moduleHost: { models } });
  const answer = JSON.parse(await asker.call(ctx, nameIt()));
  expect(answer).toMatchObject({ ok: true, result: { text: 'Vireo, named' }, cost: [{ microdollars: 7, label: 'fake/model' }] });
  expect(seen).toHaveLength(1);
  expect(seen[0]?.asking).toEqual({ module: '@acme/asker' });
  expect(seen[0]?.request).toMatchObject({ label: 'asker.name-it', userMessage: 'Vireo' });
});

test("an ask carrying a spent budget is refused in listen-fire's words, and the embedder's models are not asked", async () => {
  const { seen, models } = keeping({ text: 'never', cost: [] });
  const asker = await loadComponent(ASKER, { declared: { package: '@acme/asker', capabilities: ['models'] }, moduleHost: { models } });
  const answer = JSON.parse(await asker.call(ctx, nameIt({ budget: { remainingMicrodollars: 0 } })));
  expect(answer).toMatchObject({ ok: false, error: { code: 'budget_spent', message: BUDGET_SPENT } });
  expect(seen).toEqual([]);
});

test("the embedder's models may answer the budget refusal, with what it spent, and the call answers it", async () => {
  const { models } = keeping({ error: { kind: 'budget', message: BUDGET_SPENT }, cost: [{ microdollars: 3, label: 'fake/model' }] });
  const asker = await loadComponent(ASKER, { declared: { package: '@acme/asker', capabilities: ['models'] }, moduleHost: { models } });
  const answer = JSON.parse(await asker.call(ctx, nameIt({ budget: { remainingMicrodollars: 100 } })));
  expect(answer).toMatchObject({ ok: false, error: { code: 'budget_spent', message: BUDGET_SPENT }, cost: [{ microdollars: 3, label: 'fake/model' }] });
});

test("a failure of the embedder's models fails the call with its message", async () => {
  const models: HostModels = async () => {
    throw new Error('the fake model is down');
  };
  const asker = await loadComponent(ASKER, { declared: { package: '@acme/asker', capabilities: ['models'] }, moduleHost: { models } });
  const answer = JSON.parse(await asker.call(ctx, nameIt()));
  expect(answer).toMatchObject({ ok: false, error: { message: expect.stringContaining('the fake model is down') } });
});

test('a component that declares models is refused at load when the embedder lends none', async () => {
  await expect(loadComponent(ASKER, { declared: { package: '@acme/asker', capabilities: ['models'] } })).rejects.toThrow(
    '@acme/asker declares models, and this host was given no models (moduleHost.models)',
  );
});

test("a component that does not declare models answers the kit's refusal when it asks", async () => {
  const { seen, models } = keeping({ text: 'never', cost: [] });
  const undeclared = await loadComponent(UNDECLARED, { declared: { package: '@acme/undeclared', capabilities: [] }, moduleHost: { models } });
  const answer = JSON.parse(await undeclared.call(ctx, nameIt()));
  expect(answer).toMatchObject({ ok: false, error: { message: '@acme/asker asked for a model but does not declare models in lf.capabilities. (MODULE_CAPABILITY_NOT_LENT)' } });
  expect(seen).toEqual([]);
});

test('a component that imports host-models but declares nothing is refused at load', async () => {
  const { models } = keeping({ text: 'never', cost: [] });
  await expect(loadComponent(ASKER, { declared: { package: '@acme/asker', capabilities: [] }, moduleHost: { models } })).rejects.toThrow(
    'module "@acme/asker" declares capabilities [] in its package, but its component imports [models]: rebuild it with the module kit, or correct lf.capabilities',
  );
});

test("a component's ask names its call to the host, and reaches the embedder's models without that name", async () => {
  const { seen, models } = keeping({ text: 'Vireo, named', cost: [] });
  const asker = await loadComponent(ASKER, { declared: { package: '@acme/asker', capabilities: ['models'] }, moduleHost: { models } });
  expect(JSON.parse(await asker.call(ctx, nameIt()))).toMatchObject({ ok: true });
  expect(seen[0]?.request).not.toHaveProperty('lfCall');
});

test('a models ask in flight when its call passes its deadline is cut, as a request of the call is, so the module waits on nothing after its call', async () => {
  let asked = 0;
  // The embedder's models never answer: only the host's cut ends the module's wait.
  const models: HostModels = () => {
    asked += 1;
    return new Promise(() => {});
  };
  const asker = await loadComponent(ASKER, { declared: { package: '@acme/asker', capabilities: ['models'] }, moduleHost: { models }, callDeadlineMs: 300 });
  const waiting = () => process.getActiveResourcesInfo().filter((kind) => kind === 'Timeout').length;
  const before = waiting();
  await expect(asker.call(ctx, nameIt())).rejects.toThrow('module "asker" did not answer "invokePlugin" within 0.3s');
  expect(asked).toBe(1);
  // A module task still waiting keeps the component runtime's own timers armed; once the ask is cut, the task ends and they stop.
  const deadline = Date.now() + 5_000;
  while (waiting() > before && Date.now() < deadline) await new Promise((done) => setTimeout(done, 50));
  // A timer armed before the call (an earlier test's) may end meanwhile: none of the call's may remain.
  expect(waiting()).toBeLessThanOrEqual(before);
});

function invoking(name: string, config: Record<string, unknown>, extra: Record<string, unknown> = {}) {
  return {
    envelope: { protocolVersion: PROTOCOL_VERSION, method: 'invokePlugin', cacheScopeId: 's', params: { name, config, extractedContext: {} }, ...extra },
    method: 'invokePlugin',
  };
}

// As listen-fire's door (`crates/module-component/src/host_models.rs` `ask`): an instance has at most 4 asks in
// flight, and a fifth is refused at once, not held for a place.
test("a fifth ask while four of its instance are in flight is refused in listen-fire's words, and only four reach the embedder's models", async () => {
  let inFlight = 0;
  let most = 0;
  const carried: unknown[] = [];
  const models: HostModels = async (request) => {
    carried.push(request.budget?.remainingMicrodollars);
    inFlight += 1;
    most = Math.max(most, inFlight);
    await new Promise((done) => setTimeout(done, 50));
    inFlight -= 1;
    return { text: 'named', cost: [{ microdollars: 7, label: 'fake/model' }] };
  };
  const asker = await loadComponent(ASKER, { declared: { package: '@acme/asker', capabilities: ['models'] }, moduleHost: { models } });
  const answer = JSON.parse(await asker.call(ctx, invoking('ask-five', { name: 'Vireo' }, { budget: { remainingMicrodollars: 1000 } })));
  expect(answer).toMatchObject({ ok: false, error: { message: expect.stringContaining('this module has 4 model calls in flight already, the most one module may at once') } });
  expect(most).toBe(4);
  // Made together, the four carry the one figure the call was given, as in listen-fire.
  expect(carried).toEqual([1000, 1000, 1000, 1000]);
  // The places are given back as the asks end: the next call's ask is asked.
  expect(JSON.parse(await asker.call(ctx, nameIt()))).toMatchObject({ ok: true });
  expect(carried).toHaveLength(5);
});

test("a model request over 4194304 bytes is refused in listen-fire's words, and the embedder's models are not asked", async () => {
  const { seen, models } = keeping({ text: 'never', cost: [] });
  const asker = await loadComponent(ASKER, { declared: { package: '@acme/asker', capabilities: ['models'] }, moduleHost: { models } });
  const answer = JSON.parse(await asker.call(ctx, invoking('name-it', { name: 'x'.repeat(4 * 1024 * 1024) })));
  expect(answer).toMatchObject({ ok: false, error: { message: expect.stringMatching(/a model request is at most 4194304 bytes; this one is \d+/) } });
  expect(seen).toEqual([]);
});
