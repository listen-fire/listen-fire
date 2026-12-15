// A module that fills the models role, for the tests of the kit's role build
// and of the module runtime that loads one. `models.call` answers the prompt
// back; a call with a `fetch` url fetches it and answers the body, so a test
// reads what the host let the module reach.

import { log } from 'lf:module/host@0.1.0';
import type { WireSlotManifestShape } from 'engine-contracts/slots';
import { SlotRefusal, type SlotAnswer } from 'module-runtime/module_wire/slot_answer';

import { componentRole } from '../../../component/role_entry';

const manifest: WireSlotManifestShape = { protocolVersion: 2, name: 'models-echo', kind: 'core', slot: 'models', methods: ['models.call'] };

// The ways an answer can go wrong inside the module, for the tests of the
// entry that must turn each into an answer.
async function misbehaving(how: string, code: unknown): Promise<unknown> {
  if (how === 'throw') throw new Error('the module threw');
  if (how === 'reject') return Promise.reject(new Error('the module rejected'));
  if (how === 'bigint') return { count: 10n };
  if (how === 'scalar') return 7;
  if (how === 'refuse') throw new SlotRefusal(String(code), 'the module refused with a code of its own choosing');
  throw new SlotRefusal('bad_misbehaving', `no way "${how}"`);
}

export const answer: SlotAnswer = async (method, params) => {
  if (method === 'probe.misbehave') return misbehaving(String(params.how), params.code);
  if (method !== 'models.call') throw new SlotRefusal('method_not_implemented', `no method "${method}"`);
  const url = params.fetch;
  if (typeof url === 'string') return { fetched: await (await fetch(url)).text() };
  const prompt = String(params.prompt);
  log('info', `models-echo answers ${prompt}`);
  return { text: `echo: ${prompt}` };
};

export const models = componentRole({ manifest, answer });
