// A module that fills the judge role and asks the host's models role (`lf.capabilities: ["models"]`), for the kit's run of a
// judge (module_kit_roles.test.ts). `judge.arbitrate` refuses candidates that are not a list before it asks anything, asks
// the models role once, and answers the `match_index` of the JSON the model wrote when it names a candidate; it declines,
// with `judgeUnavailable`, when the call failed, and picks none when the answer is not that JSON.
// Each other export breaks one of the judge's cases, and the kit fails it by name: `judgePicksAnyway` picks candidate 1 when
// the models role failed; `judgeNeverAsks` picks candidate 1 without asking (so also while the models role fails, and from text it did not ask for);
// `judgePicksPast` answers an index past the candidates where it would have named one.

import type { WireSlotManifestShape } from 'engine-contracts/slots';
import { SlotRefusal, type SlotAnswer } from '../../../../../packages/module-runtime/module_wire/slot_answer';

import { componentModels } from '../../../../../packages/module-kit/component/host_models';
import { componentRole } from '../../../../../packages/module-kit/component/role_entry';

const manifest: WireSlotManifestShape = { protocolVersion: 2, name: '@acme/models-echo', kind: 'core', slot: 'judge', methods: ['judge.arbitrate'] };

type Breaks = 'picksAnyway' | 'neverAsks' | 'picksPast' | undefined;

function judging(breaks?: Breaks): SlotAnswer {
  return async (method, params) => {
    if (method !== 'judge.arbitrate') throw new SlotRefusal('method_not_implemented', `no method "${method}"`);
    const candidates = params.candidates;
    if (!Array.isArray(candidates)) throw new SlotRefusal('bad_request', 'judge.arbitrate: candidates: expected a list');
    if (breaks === 'neverAsks') return { index: 1, cost: [] };
    let text: string;
    try {
      text = await componentModels.chat({ label: 'judge.ask', system: 'Pick the candidate the asserted record is, as JSON { "match_index": n | null }.', userMessage: JSON.stringify({ asserted: params.asserted, candidates }) });
    } catch (failed) {
      if (breaks === 'picksAnyway') return { index: 1, cost: [] };
      return { index: null, judgeUnavailable: `the models role failed: ${failed instanceof Error ? failed.message : String(failed)}`, cost: [] };
    }
    let picked: unknown;
    try {
      picked = (JSON.parse(text) as { match_index?: unknown }).match_index;
    } catch {
      return { index: null, cost: [] };
    }
    const named = typeof picked === 'number' && Number.isInteger(picked) && picked >= 0 && picked < candidates.length;
    if (named && breaks === 'picksPast') return { index: candidates.length, cost: [] };
    return { index: named ? picked : null, cost: [] };
  };
}

export const judgeAsker = componentRole({ manifest, answer: judging() });
export const judgePicksAnyway = componentRole({ manifest, answer: judging('picksAnyway') });
export const judgeNeverAsks = componentRole({ manifest, answer: judging('neverAsks') });
export const judgePicksPast = componentRole({ manifest, answer: judging('picksPast') });
