// The entry a WebAssembly component built for a host role exports (`lf.role`):
// one slot request in, one answer out, answered by the same rules a served slot
// module answers by (`module-runtime`'s `answerSlotRequest`), so the answer
// function of a slot module plugs in unchanged. The module reaches out through
// the component's global `fetch` and the host's `log` import, as an adapter
// does, and is lent nothing else. The component's own file installs the
// globals (`component/install`).

import type { WireSlotManifestShape } from 'engine-contracts/slots';
import { answerSlotRequest, type SlotAnswer } from 'module-runtime/module_wire/slot_answer';

import { startDrawing } from './random';

export interface ComponentRoleOptions {
  /** What the module answers `manifest` with. */
  manifest: WireSlotManifestShape;
  /** The slot's answer for every other method. */
  answer: SlotAnswer;
}

function badRequest(message: string): string {
  return JSON.stringify({ ok: false, error: { code: 'bad_request', message, retryable: false } });
}

/**
 * The role's export of a component built from `options`: `handle` takes the
 * slot request `{ protocolVersion, method, params, settings }` as text and
 * answers `{ ok, result }` or `{ ok: false, error }` as text. It never throws:
 * an error escaping `handle` traps the component, and the host then never sees
 * its message.
 */
export function componentRole(options: ComponentRoleOptions): { handle(envelope: string): Promise<string> } {
  return {
    async handle(envelope) {
      startDrawing();
      let parsed: unknown;
      try {
        parsed = JSON.parse(envelope);
      } catch (error) {
        return badRequest(`the request is not JSON: ${error instanceof Error ? error.message : String(error)}`);
      }
      const answered = await answerSlotRequest(options.manifest, options.answer, parsed);
      return answered.status === 200 ? JSON.stringify(answered.body) : badRequest('the request is not the slot protocol\'s envelope');
    },
  };
}
