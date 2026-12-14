// A judge module for the tests: the judge slot's one method
// (docs/contracts/judge-slot.md) served as adapter protocol 2 over HTTP. It
// appends each question it is asked, one JSON line, to the file `JUDGE_LOG`
// names, and answers `JUDGE_PICK` as the candidate's index, or null (create);
// with `JUDGE_FAILS` set it answers every question with an error.

import { appendFileSync } from 'node:fs';

import { serveSlot } from 'movement-engine/public/module-wire';

void serveSlot({
  manifest: { protocolVersion: 2, name: 'acme_judge', kind: 'core', slot: 'judge', methods: ['judge.arbitrate'] },
  print: true,
  answer: async (method, params) => {
    if (method !== 'judge.arbitrate') throw new Error(`no method "${method}"`);
    appendFileSync(process.env.JUDGE_LOG ?? '', `${JSON.stringify(params)}\n`);
    if (process.env.JUDGE_FAILS !== undefined) throw new Error('the test judge fails every question');
    const pick = process.env.JUDGE_PICK;
    return { index: pick === undefined ? null : Number(pick), cost: [] };
  },
});
