// A module that fills the judge role and asks the host's models role
// (`lf.capabilities: ["models"]`), for the tests of that lend. `probe.ask`
// asks `times` calls at once (1 when not given), each with a message of `size`
// characters ("hi" when not given), and answers what each gave back and every
// cost line the answers charged.

import '../../../component/install';

import type { WireCostLineShape } from 'engine-contracts';
import type { WireSlotManifestShape } from 'engine-contracts/slots';
import { SlotRefusal, type SlotAnswer } from 'module-runtime/module_wire/slot_answer';

import { componentModels } from '../../../component/host_models';
import { componentRole } from '../../../component/role_entry';

const manifest: WireSlotManifestShape = { protocolVersion: 2, name: '@acme/asker', kind: 'core', slot: 'judge', methods: ['judge.arbitrate'] };

const answer: SlotAnswer = async (method, params) => {
  if (method !== 'probe.ask') throw new SlotRefusal('method_not_implemented', `no method "${method}"`);
  const cost: WireCostLineShape[] = [];
  const models = componentModels({ charge: (line) => void cost.push(line) });
  const times = typeof params.times === 'number' ? params.times : 1;
  // A message of `size` characters is made here, so a test need not send one that large.
  const userMessage = typeof params.size === 'number' ? 'x'.repeat(params.size) : 'hi';
  const asked = await Promise.allSettled(Array.from({ length: times }, () => models.chat({ label: 'judge.ask', system: 'sys', userMessage })));
  const answers = asked.map((each) => (each.status === 'fulfilled' ? { text: each.value } : { refused: each.reason instanceof Error ? each.reason.message : String(each.reason) }));
  return { answers, cost };
};

export const judge = componentRole({ manifest, answer });
