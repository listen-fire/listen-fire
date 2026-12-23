// The judge role's echo, for the tests of a Node host that loads a role component: its manifest names
// the judge slot, and it answers `judge.arbitrate` with no candidate picked.

import '../../../component/install';

import type { WireSlotManifestShape } from 'engine-contracts/slots';
import { SlotRefusal, type SlotAnswer } from 'module-runtime/module_wire/slot_answer';

import { componentRole } from '../../../component/role_entry';

const manifest: WireSlotManifestShape = { protocolVersion: 2, name: 'judge-echo', kind: 'core', slot: 'judge', methods: ['judge.arbitrate'] };

const answer: SlotAnswer = async (method) => {
  if (method !== 'judge.arbitrate') throw new SlotRefusal('method_not_implemented', `no method "${method}"`);
  return { index: null, cost: [] };
};

export const judge = componentRole({ manifest, answer });
