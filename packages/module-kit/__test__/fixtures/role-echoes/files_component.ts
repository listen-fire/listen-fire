// A module that fills the files role, for the test that the kit builds a role's world.

import '../../../component/install';

import type { WireSlotManifestShape } from 'engine-contracts/slots';
import { SlotRefusal, type SlotAnswer } from 'module-runtime/module_wire/slot_answer';

import { componentRole } from '../../../component/role_entry';

const manifest: WireSlotManifestShape = { protocolVersion: 2, name: 'files-echo', kind: 'core', slot: 'files', methods: ['files.put'] };

const answer: SlotAnswer = async (method) => {
  throw new SlotRefusal('method_not_implemented', `no method "${method}"`);
};

export const files = componentRole({ manifest, answer });
