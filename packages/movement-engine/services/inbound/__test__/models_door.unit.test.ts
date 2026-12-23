// The models door a module served as a process asks through, on a Node host: it answers the same
// refusals as listen-fire's door, with the same kinds and words. An ask whose budget is spent is answered
// the budget's refusal as data without asking the host's models; a module the host says does not declare
// `models` is answered 403 `capability_not_lent`; the host's models may answer the budget's refusal too.

import { BUDGET_SPENT_MESSAGE, type HostModelRequestShape } from 'engine-contracts';

import { answerModels, HostModelNotLent, type HostModelCall, type PushStore } from '../push';

const store: PushStore = {
  authenticate: async () => ({ kind: 'authenticated', caller: { teamId: 't', adapterType: 'crm', credentialsId: 'c' } }),
  keepArrivals: async () => {},
  notify: () => {},
};

const ASK: HostModelRequestShape = { label: 'crm.match', system: 'Match it', userMessage: 'Kestrel' };

function asking(models: HostModelCall, body: unknown = ASK) {
  return answerModels(store, { adapterType: 'crm', headers: {}, body }, models);
}

test("the host's answer is the door's", async () => {
  const answer = await asking(async () => ({ text: 'Kestrel Ltd', cost: [{ microdollars: 7, label: 'fake/model' }] }));
  expect(answer).toEqual({ status: 200, body: { text: 'Kestrel Ltd', cost: [{ microdollars: 7, label: 'fake/model' }] } });
});

test("an ask whose budget is spent is refused in listen-fire's words, and the host's models are not asked", async () => {
  const asked: unknown[] = [];
  const models: HostModelCall = async (input) => {
    asked.push(input);
    return { text: 'never', cost: [] };
  };
  for (const remainingMicrodollars of [0, -5]) {
    expect(await asking(models, { ...ASK, budget: { remainingMicrodollars } })).toEqual({
      status: 200,
      body: { error: { kind: 'budget', message: BUDGET_SPENT_MESSAGE }, cost: [] },
    });
  }
  expect(asked).toEqual([]);
});

test("the host's models may answer the budget's refusal, with what they spent", async () => {
  const refusal = { error: { kind: 'budget' as const, message: BUDGET_SPENT_MESSAGE }, cost: [{ microdollars: 3, label: 'fake/model' }] };
  expect(await asking(async () => refusal, { ...ASK, budget: { remainingMicrodollars: 100 } })).toEqual({ status: 200, body: refusal });
});

test('a module that does not declare models is answered 403 capability_not_lent, in listen-fire\'s words', async () => {
  const answer = await asking(async () => {
    throw new HostModelNotLent('@acme/crm');
  });
  expect(answer).toEqual({
    status: 403,
    body: { error: 'capability_not_lent', message: '@acme/crm asked for a model but does not declare models in lf.capabilities. (MODULE_CAPABILITY_NOT_LENT)' },
  });
});
