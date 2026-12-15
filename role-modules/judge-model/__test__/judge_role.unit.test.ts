// The judge's answer served as the judge slot, its model call asked of a fake
// models role: the slot's conformance kit, a judged question answered with
// what the asked call cost, and a model call that fails declining with why.

import { JUDGE_METHODS, JudgeArbitrateAnswer } from 'engine-contracts/slots';
import type { ModuleChat, ModuleModels, ModuleSpend } from '@listen-fire/module-kit/define';
import { SlotClient, commonSlotCases, judgeSlotCases, serveSlot, type ServedSlot } from 'module-runtime/module-wire';

import { MANIFEST, judgeAnswer } from '../judge_role';

type Asked = ModuleChat & { toolName: string; toolDescription: string };

/** A models role that judges every question "candidate 1, sure", or fails with `failing`. */
function fakeModels(asked: Asked[], failing?: string): (spend: ModuleSpend) => ModuleModels {
  return (spend) => ({
    chat: async () => {
      throw new Error('the judge asks for structured answers only');
    },
    chatStructured: async ({ schema, ...request }) => {
      asked.push(request);
      if (failing !== undefined) throw new Error(failing);
      spend.charge({ label: 'anthropic/claude-sonnet-5', microdollars: 45 });
      return schema.parse({ match_index: 1, confidence: 0.9, reasoning: 'same domain' });
    },
  });
}

// Two candidates the rules cannot tell apart: both match the name fuzzily.
const QUESTION = {
  asserted: { name: 'Acme', domain: 'acme.com' },
  candidates: [
    { adapterType: 'crm', recordType: 'Company', externalId: 'c1', data: { name: 'ACME Inc', domain: 'acme.io' } },
    { adapterType: 'crm', recordType: 'Company', externalId: 'c2', data: { name: 'Acme Ltd', domain: 'acme.com' } },
  ],
  recordType: 'Company',
  constraints: { any: [{ all: [{ field: 'name', fuzzy: true }] }] },
  languageVersion: '0.18.0',
};

let asked: Asked[];
let served: ServedSlot;

beforeEach(async () => {
  asked = [];
  served = await serveSlot({ manifest: MANIFEST, answer: judgeAnswer(fakeModels(asked)) });
});

afterEach(async () => {
  await served.close();
});

describe('the judge slot conformance kit', () => {
  for (const conformance of [...commonSlotCases('judge', JUDGE_METHODS), ...judgeSlotCases]) {
    it(conformance.name, async () => {
      await conformance.run(new SlotClient(served.address, {}));
    });
  }
});

it('asks the models role once and answers its pick with what the call cost', async () => {
  const answer = await new SlotClient(served.address, {}).read('judge.arbitrate', QUESTION, JudgeArbitrateAnswer);
  expect(answer).toEqual({ index: 1, cost: [{ label: 'anthropic/claude-sonnet-5', microdollars: 45 }] });
  expect(asked).toHaveLength(1);
  expect(asked[0]).toMatchObject({ label: 'tg_entity_match', model: 'claude-sonnet-5', toolName: 'verdict' });
  expect(asked[0]?.userMessage).toContain('ACME Inc');
  expect(asked[0]?.userMessage).toContain('Acme Ltd');
});

it('declines when the model call fails, and says why rather than reading as a considered decline', async () => {
  const failing = await serveSlot({ manifest: MANIFEST, answer: judgeAnswer(fakeModels([], 'the models role did not answer')) });
  try {
    const answer = await new SlotClient(failing.address, {}).read('judge.arbitrate', QUESTION, JudgeArbitrateAnswer);
    expect(answer).toEqual({ index: null, cost: [], judgeUnavailable: 'the models role did not answer' });
  } finally {
    await failing.close();
  }
});

it('is named as the judge role module @lf/model', () => {
  expect(MANIFEST).toEqual({ protocolVersion: 2, name: '@lf/model', kind: 'core', slot: 'judge', methods: ['judge.arbitrate'] });
});
