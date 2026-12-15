// A third-party models module for the tests: the models slot's one method
// (docs/contracts/models-slot.md) served as adapter protocol 2 over HTTP, on
// the socket listen-fire names (`MODULE_SOCKET`). It answers every call with the
// same extraction record (a `Line` holding its answer), priced at 2500
// microdollars, and the tokens it spent; with `ACME_LLM_NO_USAGE` set it leaves
// the tokens out, as a module must not. `ACME_LLM_TRUNCATED` makes it answer that
// it is still cut off after `ACME_LLM_CONTINUATIONS` continuations (default 0);
// with only `ACME_LLM_CONTINUATIONS` it answers that it continued that many
// times and finished. `ACME_LLM_COST` (JSON) replaces the cost lines it answers.

import { serveSlot } from 'movement-engine/public/module-wire';

import { ACME_LLM_ANSWER } from './project';

void serveSlot({
  manifest: { protocolVersion: 2, name: 'acme_llm', kind: 'core', slot: 'models', methods: ['models.call'] },
  print: true,
  answer: async (method) => {
    if (method !== 'models.call') throw new Error(`no method "${method}"`);
    const usage = process.env.ACME_LLM_NO_USAGE ? {} : { usage: { inputTokens: 12, outputTokens: 7 } };
    const continuations = Number(process.env.ACME_LLM_CONTINUATIONS ?? 0);
    const widened = { ...(process.env.ACME_LLM_TRUNCATED ? { truncated: true } : {}), ...(continuations > 0 ? { continuations } : {}) };
    return { ...widened, text: JSON.stringify({ record: { Line: { value: ACME_LLM_ANSWER, evidence: { item: 0, quote: 'Vireo Robotics' } } } }), cost: process.env.ACME_LLM_COST ? JSON.parse(process.env.ACME_LLM_COST) : [{ label: 'acme_llm/small', microdollars: 2500 }], ...usage };
  },
});
