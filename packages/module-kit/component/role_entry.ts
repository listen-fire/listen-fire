// The entry a WebAssembly component built for a host role exports (`lf.role`: models, judge, ocr, wake or files):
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

function refusal(code: string, message: string): string {
  return JSON.stringify({ ok: false, error: { code, message, retryable: false } });
}

/** The result of an ok answer, when it is something a role's answer can carry: an object, or nothing. */
function carriesOnlyAnObject(body: unknown): boolean {
  if (body === null || typeof body !== 'object' || Reflect.get(body, 'ok') !== true) return true;
  const result = Reflect.get(body, 'result');
  return result === null || typeof result === 'object';
}

/**
 * The role's export of a component built from `options`: `handle` takes the
 * slot request `{ protocolVersion, method, params, settings }` as text and
 * answers `{ ok, result }` or `{ ok: false, error }` as text. Whatever goes
 * wrong inside it becomes an answer: an error escaping `handle` traps the
 * component, and the host then never sees its message.
 */
export function componentRole(options: ComponentRoleOptions): { handle(envelope: string): Promise<string> } {
  return {
    async handle(envelope) {
      try {
        startDrawing();
        let parsed: unknown;
        try {
          parsed = JSON.parse(envelope);
        } catch {
          // The parser's message may quote the envelope, whose settings hold keys.
          return refusal('bad_request', 'the request is not JSON');
        }
        const answered = await answerSlotRequest(options.manifest, options.answer, parsed);
        if (answered.status !== 200) return refusal('bad_request', 'the request is not the slot protocol\'s envelope');
        if (!carriesOnlyAnObject(answered.body)) return refusal('module_error', 'the answer is not an object');
        return JSON.stringify(answered.body);
      } catch (error) {
        return refusal('module_error', error instanceof Error ? error.message : String(error));
      }
    },
  };
}
