// The models a product lends a module over its models role (`hostModelsOverRole`) make the two price checks
// listen-fire's door makes, in its order (`crates/lf/src/llm_calls.rs` `answer_by_module`): an ask whose prompt
// alone, at the role's published input price, costs more than the ask's budget leaves is refused before the role
// is asked; an answer that spent tokens and reports no cost is refused, unless the role prices the model at nothing.

import type { HostModelRequestShape } from 'engine-contracts';
import type { RoleComponent } from 'module-kit/component_role_host';

import { hostModelsOverRole } from '../roles';

const BUDGET_SPENT = "this run's cost budget is spent: the priced call was refused before it started";

/** A models role that publishes `prices` and answers every `models.call` with `answer`. */
function role(input: { prices?: Record<string, { input: number; output: number }>; answer: Record<string, unknown> }) {
  const asked: string[] = [];
  const component: RoleComponent = {
    role: 'models',
    package: 'models=@acme/models',
    manifest: { protocolVersion: 2, protocolMinor: 0, name: 'acme_models', kind: 'core', slot: 'models', methods: input.prices === undefined ? [] : ['models.prices'] },
    handle: async () => {
      throw new Error('the fake answers calls, not envelopes');
    },
    call: async (method) => {
      asked.push(method);
      return method === 'models.prices' ? { prices: input.prices } : input.answer;
    },
  };
  return { asked, component };
}

const ANSWERED = { text: 'Vireo, named', usage: { inputTokens: 3, outputTokens: 2 }, cost: [{ microdollars: 7, label: 'model:claude-sonnet-5' }] };
/** "Name it" and "Vireo": 12 characters, 3 tokens at four characters a token, so 3 microdollars at 1 a token. */
const ASK = (remainingMicrodollars: number | null): HostModelRequestShape => ({ label: 'asker.name-it', system: 'Name it', userMessage: 'Vireo', budget: { remainingMicrodollars } });
const ONE_A_TOKEN = { 'claude-sonnet-5': { input: 1, output: 1 } };

test("an ask whose prompt costs more than its budget leaves is refused in listen-fire's words before the role is asked", async () => {
  const { asked, component } = role({ prices: ONE_A_TOKEN, answer: ANSWERED });
  expect(await hostModelsOverRole(component)(ASK(2), { module: '@acme/asker' })).toEqual({ error: { kind: 'budget', message: BUDGET_SPENT }, cost: [] });
  expect(asked).toEqual(['models.prices']);
});

test("an ask whose prompt's floor fits what is left, or that carries no limit, is answered", async () => {
  const { asked, component } = role({ prices: ONE_A_TOKEN, answer: ANSWERED });
  const models = hostModelsOverRole(component);
  expect(await models(ASK(3), { module: '@acme/asker' })).toMatchObject({ text: 'Vireo, named', cost: [{ microdollars: 7, label: 'model:claude-sonnet-5' }] });
  expect(await models(ASK(null), { module: '@acme/asker' })).toMatchObject({ text: 'Vireo, named' });
  expect(asked).toEqual(['models.prices', 'models.call', 'models.call']);
});

test('a role that publishes no prices is asked whatever the floor, as the tool asks it', async () => {
  const { asked, component } = role({ answer: ANSWERED });
  expect(await hostModelsOverRole(component)(ASK(1), { module: '@acme/asker' })).toMatchObject({ text: 'Vireo, named' });
  expect(asked).toEqual(['models.call']);
});

test("an answer that spent tokens and reports no cost is refused in listen-fire's words", async () => {
  const { component } = role({ prices: ONE_A_TOKEN, answer: { ...ANSWERED, cost: [] } });
  await expect(hostModelsOverRole(component)(ASK(100), { module: '@acme/asker' })).rejects.toThrow(
    "models=@acme/models: models.call answered 5 tokens spent on claude-sonnet-5 and no cost: a priced call reports what it cost (docs/contracts/models-slot.md), and an answer the run's cost cap cannot count is refused",
  );
});

test('an answer at no cost is taken from a role that prices the model at nothing', async () => {
  const { component } = role({ prices: { 'claude-sonnet-5': { input: 0, output: 0 } }, answer: { ...ANSWERED, cost: [] } });
  expect(await hostModelsOverRole(component)(ASK(100), { module: '@acme/asker' })).toMatchObject({ text: 'Vireo, named', cost: [] });
});

// As `crates/lf/src/llm_calls.rs` `asked_call` words it: the model's name as written, unquoted.
test("an ask for a model no call names is refused in listen-fire's words, before the role is asked", async () => {
  const { asked, component } = role({ prices: ONE_A_TOKEN, answer: ANSWERED });
  await expect(hostModelsOverRole(component)({ ...ASK(100), model: 'text-embedding-3-small' }, { module: '@acme/asker' })).rejects.toThrow(
    /^model text-embedding-3-small is not a model a call names$/,
  );
  expect(asked).toEqual([]);
});

// As `crates/lf/src/models.rs` `price_table_of` reads a published table: a row that is not a price (a missing or
// negative rate) is skipped, and the rows that are prices still hold.
test('a row of the published prices that is not a price is skipped, and the other rows still set the floor', async () => {
  const prices = { 'claude-sonnet-5': { input: 1, output: 1 }, 'claude-opus-5': { input: -1, output: 1 } };
  const { asked, component } = role({ prices, answer: ANSWERED });
  const models = hostModelsOverRole(component);
  expect(await models(ASK(2), { module: '@acme/asker' })).toEqual({ error: { kind: 'budget', message: BUDGET_SPENT }, cost: [] });
  expect(await models({ ...ASK(1), model: 'claude-opus-5' }, { module: '@acme/asker' })).toMatchObject({ text: 'Vireo, named' });
  expect(asked).toEqual(['models.prices', 'models.call']);
});
