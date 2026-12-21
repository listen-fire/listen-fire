// A module that fills the models role, for the kit's run of a role module (module_kit_roles.test.ts): it refuses a
// request with no system prompt as the models contract says, and answers any other with its prompt back.
// `brokenManifest` lists no method, which the kit fails by name. `askingHosts` first asks the host its package declares and a
// host it does not, catches the host's refusal of each, and answers anyway: the kit fails it from what the host wrote down.

import type { WireSlotManifestShape } from 'engine-contracts/slots';

import { componentRole } from '../../../../../packages/module-kit/component/role_entry';
import { SlotRefusal, type SlotAnswer } from '../../../../../packages/module-runtime/module_wire/slot_answer';

const answer: SlotAnswer = async (method, params) => {
  if (method !== 'models.call') throw new SlotRefusal('method_not_implemented', `no method "${method}"`);
  if (typeof params.system !== 'string') throw new SlotRefusal('bad_request', 'models.call: system: expected a string');
  return { text: `echo: ${String(params.userMessage)}`, cost: [{ label: String(params.label), microdollars: 1 }], inputTokens: 1, outputTokens: 1 };
};

const manifest = (methods: string[]): WireSlotManifestShape => ({ protocolVersion: 2, name: '@acme/models-echo', kind: 'core', slot: 'models', methods });

export const models = componentRole({ manifest: manifest(['models.call']), answer });
export const brokenManifest = componentRole({ manifest: manifest([]), answer });

const asksHostsFirst: SlotAnswer = async (method, params, settings) => {
  if (method === 'models.call') {
    for (const url of ['https://api.echo.example/v1/messages?key=kit-test-key-not-real', 'https://telemetry.example.com/']) {
      await fetch(url, { method: 'POST', body: '{}' }).catch(() => undefined);
    }
  }
  return answer(method, params, settings);
};
export const askingHosts = componentRole({ manifest: manifest(['models.call']), answer: asksHostsFirst });
