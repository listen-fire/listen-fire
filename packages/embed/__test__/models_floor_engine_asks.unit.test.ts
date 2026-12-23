// The engine's own model calls over a models role (an extraction, a judge's ask) meet listen-fire's two price
// checks (`crates/lf/src/llm_calls.rs` `answer_by_module`), made by the one client a module's ask meets them in too:
// a prompt whose floor price is more than the run has left is refused as the budget's refusal before the role is
// asked; an answer that spent tokens and reports no cost is refused.

import { BUDGET_SPENT_MESSAGE } from 'engine-contracts';
import type { ModuleLog } from 'module-kit';
import type { RoleComponent } from 'module-kit/component_role_host';
import { pricedModels } from 'movement-engine/public/embed';
import { SpendMeter, isBudgetExhausted, metered, underSpendMeter } from 'movement-engine/public/models';

import { createEmbeddedHost, memoryEmbeddedHostStore, type EmbeddedRunLimits } from '..';
import { modelsOverRole } from '../roles';

jest.setTimeout(180_000);

const SILENT: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };
const SPENT = { inputTokens: 10, outputTokens: 5 };

type Asked = { method: string; params: Record<string, unknown> };

/** A models role that publishes a price of one microdollar an input token for claude-sonnet-5, and answers each call by `reply`. */
function pricedRole(reply: () => unknown = () => ({ text: '{"record":{"Line":{"value":"Welcome, Acme","evidence":{"item":0,"quote":"Acme"}}}}', usage: SPENT, cost: [{ microdollars: 7, label: 'model:claude-sonnet-5' }] })) {
  const asked: Asked[] = [];
  const role: RoleComponent & { asked: Asked[] } = {
    role: 'models',
    package: 'models=@acme/models',
    manifest: { protocolVersion: 2, protocolMinor: 0, name: 'acme_models', kind: 'core', slot: 'models', methods: ['models.call', 'models.prices'] },
    asked,
    handle: async () => {
      throw new Error('the fake answers calls, not envelopes');
    },
    call: async (method, params) => {
      asked.push({ method, params });
      return method === 'models.prices' ? { prices: { 'claude-sonnet-5': { input: 1, output: 1 } } } : reply();
    },
  };
  return role;
}

const WELCOME = `node Welcome: "a welcome for a company" {
  Line: <text> "one friendly line welcoming the company, by name"
}

function welcome(run: <manual-[:Invocations]->>) {
  line = extractOne(["Acme"], Welcome)?.Line ?? "unnamed"
  if (line == "") { fail("no line") }
}

listen to manual-[:Invocations]-> fire welcome
`;

async function runWelcome(role: RoleComponent, limits: EmbeddedRunLimits) {
  const store = memoryEmbeddedHostStore();
  const host = createEmbeddedHost({ modules: [], store, moduleHost: () => ({ log: SILENT }), engine: { llm: pricedModels({ extractCall: modelsOverRole(role).extractCall }) }, limits });
  expect(await host.save('acme', { name: 'welcome', source: WELCOME })).toEqual({ saved: true, listens: 1 });
  const [ran] = await host.run('acme', { program: 'welcome' });
  return ran?.outcome;
}

describe("an extraction's prompt held to the run's budget", () => {
  test('one whose floor is more than the run has left is refused before the role is asked, and the run parks at its cap', async () => {
    const role = pricedRole();
    const outcome = await runWelcome(role, { costCapMicrodollars: 50 });
    expect(outcome).toEqual({ ok: true, parked: true, spentMicrodollars: 0, writes: [] });
    expect(role.asked.map(({ method }) => method)).toEqual(['models.prices']);
  });

  test('one that fits is asked', async () => {
    const role = pricedRole();
    const outcome = await runWelcome(role, { costCapMicrodollars: 1_000_000 });
    expect(outcome).toMatchObject({ ok: true, parked: false, spentMicrodollars: 7 });
    expect(role.asked.map(({ method }) => method)).toEqual(['models.prices', 'models.call']);
  });

  test('the refusal is the budget\'s, in listen-fire\'s words', async () => {
    const role = pricedRole();
    const answer = await metered(
      { system: 'Read the page.', blocks: [{ text: 'x'.repeat(400) }], label: 'extract.page', model: 'sonnet' as const, budget: { remainingMicrodollars: 99 } },
      (input) => modelsOverRole(role).extractCall.call(input),
    );
    expect(answer).toEqual({ error: { kind: 'budget', message: BUDGET_SPENT_MESSAGE }, cost: [] });
    expect(role.asked.map(({ method }) => method)).toEqual(['models.prices']);
  });
});

test('an extraction answered with tokens and no cost fails the run in listen-fire\'s words', async () => {
  const role = pricedRole(() => ({ text: '{"record":{"Line":{"value":"Welcome, Acme","evidence":{"item":0,"quote":"Acme"}}}}', usage: SPENT, cost: [] }));
  const outcome = await runWelcome(role, {});
  expect(outcome).toEqual({
    ok: false,
    error:
      "models=@acme/models: models.call answered 15 tokens spent on claude-sonnet-5 and no cost: a priced call reports what it cost (docs/contracts/models-slot.md), and an answer the run's cost cap cannot count is refused",
  });
});

describe("a judge's ask held to what its judgment has left", () => {
  const ask = { label: 'judge.arbitrate', system: 'Pick one.', userMessage: 'x'.repeat(400) };

  test('one whose floor is more is refused before the role is asked', async () => {
    const role = pricedRole();
    const refused = await underSpendMeter(new SpendMeter({ remainingMicrodollars: 99 }), () => modelsOverRole(role).asked(ask)).catch((error: unknown) => error);
    expect(isBudgetExhausted(refused)).toBe(true);
    expect(refused).toMatchObject({ message: BUDGET_SPENT_MESSAGE });
    expect(role.asked.map(({ method }) => method)).toEqual(['models.prices']);
  });

  test('one that fits is asked', async () => {
    const role = pricedRole(() => ({ text: 'one', usage: SPENT, cost: [{ microdollars: 7, label: 'model:claude-sonnet-5' }] }));
    await underSpendMeter(new SpendMeter({ remainingMicrodollars: 103 }), () => modelsOverRole(role).asked(ask));
    expect(role.asked.map(({ method }) => method)).toEqual(['models.prices', 'models.call']);
  });
});
