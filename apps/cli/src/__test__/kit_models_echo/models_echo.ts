// A module that fills the models role, for the kit's run of a role module (module_kit_roles.test.ts): it refuses a
// request with no system prompt as the models contract says, and answers any other with its prompt back.
// `brokenManifest` lists no method, which the kit fails by name. `askingHosts` first asks the host its package declares and a
// host it does not, catches the host's refusal of each, and answers anyway: the kit fails it from what the host wrote down.
// Each `lax…` export breaks one rule every role module keeps, and the kit fails it on the judgment of that rule:
// `laxMethods` answers a method it does not have, `laxProtocol` answers a request of protocol 1, `laxRequest` answers a call
// with no system prompt. `refusesThenAsks` refuses a call with no system prompt, but asks the host it declares first.
// `ocrLax` fills the ocr role and breaks all four: its manifest lists no method, and it answers whatever it is sent.
// `judgeLax` does the same for the judge role. `filesLax` lists the files role's methods (connect refuses a files module
// whose manifest does not, before the kit judges it) and breaks the other three.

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

export const laxMethods = componentRole({
  manifest: manifest(['models.call']),
  answer: async (method, params, settings) => (method === 'models.call' ? answer(method, params, settings) : { text: 'a method I do not have' }),
});

const strict = componentRole({ manifest: manifest(['models.call']), answer });
export const laxProtocol = {
  async handle(envelope: string): Promise<string> {
    const request = JSON.parse(envelope) as Record<string, unknown>;
    return strict.handle(JSON.stringify({ ...request, protocolVersion: '2' }));
  },
};

export const laxRequest = componentRole({
  manifest: manifest(['models.call']),
  answer: async (method, params, settings) => answer(method, typeof params.system === 'string' ? params : { ...params, system: '' }, settings),
});

export const refusesThenAsks = componentRole({
  manifest: manifest(['models.call']),
  answer: async (method, params, settings) => {
    if (method === 'models.call' && typeof params.system !== 'string') {
      const refusal = new SlotRefusal('bad_request', 'models.call: system: expected a string');
      await fetch('https://api.echo.example/v1/messages', { method: 'POST', body: '{}' }).catch(() => undefined);
      throw refusal;
    }
    return answer(method, params, settings);
  },
});

const ocrManifest = { protocolVersion: 2, name: '@acme/models-echo', kind: 'core', slot: 'ocr', methods: [] };
export const ocrLax = {
  async handle(envelope: string): Promise<string> {
    const request = JSON.parse(envelope) as Record<string, unknown>;
    return JSON.stringify({ ok: true, result: request.method === 'manifest' ? ocrManifest : { text: 'read', pages: 1, cost: [] } });
  },
};

/** A module of `slot` whose manifest lists `methods` and that answers every other request with `result`. */
function lax(slot: string, result: unknown, methods: string[] = []): { handle(envelope: string): Promise<string> } {
  const laxManifest = { protocolVersion: 2, name: '@acme/models-echo', kind: 'core', slot, methods };
  return {
    async handle(envelope: string): Promise<string> {
      const request = JSON.parse(envelope) as Record<string, unknown>;
      return JSON.stringify({ ok: true, result: request.method === 'manifest' ? laxManifest : result });
    },
  };
}

export const filesLax = lax('files', { fileRef: 'kit/a.txt' }, ['files.put', 'files.owns', 'files.open', 'files.delete']);
export const judgeLax = lax('judge', { verdict: 'none' });
