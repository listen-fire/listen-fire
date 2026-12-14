// How a module answers one slot request, once its body is read as JSON: the
// envelope rules every slot module obeys. Free of Node, so a module built as a
// WebAssembly component answers through the same code a served module does.

import { PROTOCOL_VERSION, protocolMinorOf } from 'engine-contracts';
import { SlotRequestEnvelope, type WireSlotManifestShape } from 'engine-contracts/slots';

export type SlotAnswer = (method: string, params: Record<string, unknown>, settings: Record<string, unknown>) => Promise<unknown>;

/** Throw from an answer to refuse with a code of the module's own. */
export class SlotRefusal extends Error {
  constructor(
    readonly code: string,
    message: string,
    readonly data?: unknown,
  ) {
    super(message);
  }
}

/** A slot manifest as written, stating the minor of adapter protocol 2 it
 *  needs its host to speak (`protocolMinorOf`): what it declares, else 0. */
function stamped(manifest: WireSlotManifestShape): WireSlotManifestShape {
  const { protocolVersion, protocolMinor, ...rest } = manifest;
  return { protocolVersion, protocolMinor: protocolMinorOf(protocolMinor !== undefined ? { protocolMinor } : {}), ...rest };
}

/** The envelope rules for one request whose body is already read as JSON,
 *  without a server: the manifest answer, the protocol version refusal, an
 *  unknown method and a module's `SlotRefusal` codes, a malformed body.
 *  `serveSlot` answers every request through it, and a host router (the
 *  platform's routes) applies the same rules by calling it. */
export async function answerSlotRequest(manifest: WireSlotManifestShape, answer: SlotAnswer, body: unknown): Promise<{ status: number; body: unknown }> {
  const envelope = SlotRequestEnvelope.safeParse(body);
  if (!envelope.success) {
    const version = body !== null && typeof body === 'object' ? Reflect.get(body, 'protocolVersion') : undefined;
    if (version !== undefined && version !== PROTOCOL_VERSION) {
      return { status: 200, body: { ok: false, error: { code: 'protocol_version', message: `this module speaks protocol ${PROTOCOL_VERSION}`, retryable: false } } };
    }
    return { status: 400, body: { error: 'bad_request' } };
  }
  const { method, params, settings } = envelope.data;
  try {
    const result = method === 'manifest' ? stamped(manifest) : await answer(method, params, settings ?? {});
    return { status: 200, body: { ok: true, result: result ?? null } };
  } catch (error) {
    const refusal = error instanceof SlotRefusal ? error : undefined;
    return {
      status: 200,
      body: {
        ok: false,
        error: {
          code: refusal?.code ?? 'module_error',
          message: error instanceof Error ? error.message : String(error),
          retryable: refusal === undefined,
          ...(refusal?.data !== undefined ? { data: refusal.data } : {}),
        },
      },
    };
  }
}
