// The entry a WebAssembly component built for a host role exports (`lf.role`: models, judge, ocr, wake or files):
// one slot request in, one answer out, answered by the same rules a served slot
// module answers by (`module-runtime`'s `answerSlotRequest`), so the answer
// function of a slot module plugs in unchanged. Each call learns who it is from
// its envelope, as an adapter's does (`component/call.ts`): the answer is handed
// the call's `ctx.fetch`, which names the call on every request, and the call's
// `ctx.config.baseUrlOverride`. One instance serves overlapping calls, so a
// request sent through the global `fetch` names no call, and a Node host refuses
// it. The component's own file installs the globals (`component/install`).

import type { WireSlotManifestShape } from 'engine-contracts/slots';
import { answerSlotRequest, SlotRefusal, type SlotAnswer } from 'module-runtime/module_wire/slot_answer';

import { lentToCall } from './call';
import { startDrawing } from './random';

/**
 * The code a files module answers a `files.put` with when the store may hold the file all the same: the
 * request was sent and no answer came, the answer could not be read, or the store answered a fault of
 * its own (a status of 500 or more). The host keeps the file's row, and `listen-fire files collect`
 * deletes the key later; any other code tells the host nothing was stored. A role answers it rather than
 * ending the call with a fault: a fault ends every call running in the instance (docs/contracts/files-slot.md).
 */
export const MAY_HAVE_STORED_CODE = 'may_have_stored';

export interface ComponentRoleOptions {
  /** What the module answers `manifest` with. */
  manifest: WireSlotManifestShape;
  /** The slot's answer for every other method, handed each call's `ctx`. */
  answer: SlotAnswer;
  /** What a call's `ctx.fetch` sends through: the component's global `fetch` when it is read, by default. */
  fetch?: typeof fetch;
  /** Asked of the settings a `manifest` request carries (what `connect` and `check` hand the module), before the manifest is answered: a throw refuses the request by its text, so a setting that is wrong fails there and not at the first read. It must send no request. */
  checkSettings?: (settings: Record<string, unknown>) => void;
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

function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

/** The refusal of a `manifest` request whose settings `checkSettings` throws at, as the answer's text. */
function settingsRefusal(options: ComponentRoleOptions, request: unknown): string | undefined {
  if (options.checkSettings === undefined || !isRecord(request) || request.method !== 'manifest') return undefined;
  try {
    options.checkSettings(isRecord(request.settings) ? request.settings : {});
    return undefined;
  } catch (error) {
    return refusal(error instanceof SlotRefusal ? error.code : 'module_error', error instanceof Error ? error.message : String(error));
  }
}

/**
 * The role's export of a component built from `options`: `handle` takes the
 * slot request `{ protocolVersion, method, params, settings }` (and the host
 * part, `lfHost`, a host lends the call through) as text and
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
        const own: typeof fetch = (input, init) => (options.fetch ?? fetch)(input, init);
        const call = lentToCall(parsed, { fetch: own });
        const refused = settingsRefusal(options, parsed);
        if (refused !== undefined) return refused;
        const ctx = { fetch: call.fetch, config: call.baseUrlOverride === undefined ? {} : { baseUrlOverride: call.baseUrlOverride } };
        const answered = await answerSlotRequest(options.manifest, options.answer, parsed, ctx);
        if (answered.status !== 200) return refusal('bad_request', 'the request is not the slot protocol\'s envelope');
        if (!carriesOnlyAnObject(answered.body)) return refusal('module_error', 'the answer is not an object');
        return JSON.stringify(answered.body);
      } catch (error) {
        return refusal('module_error', error instanceof Error ? error.message : String(error));
      }
    },
  };
}
