// The entry a WebAssembly component built from a module exports: the same
// dispatcher a served module answers through (`answer_envelope.ts`), over what
// a component can lend today, which is `fetch` and `log`. The component's own
// file installs the globals (`component/globals.ts`) and passes the host's
// `log` import, so this file loads in plain Node too.

import type { ModuleDefinition, ModuleLog } from './define';
import { answerEnvelope, type EnvelopeHost } from './answer_envelope';
import { refusingRecords } from './host_records';
import { refusingFiles, refusingIdentities, refusingKv, refusingModels } from './in_process';
import { errorAnswer, malformedRequest } from './adapter_protocol';
import { fetchAs, takeHostPart } from './component/call';
import { startDrawing } from './component/random';

export type ComponentLogLevel = 'debug' | 'info' | 'warn' | 'error';

export interface ComponentAdapterOptions {
  /** The host's `log` import. */
  log(level: ComponentLogLevel, message: string): void;
  /** The host's `base-url-override` import, read on each call a host lends
   *  nothing through its envelope (`component/call.ts`): a component's top
   *  level runs as it is built, before any host lends it anything. */
  baseUrlOverride?: () => string | undefined;
  /** What a call's `ctx.fetch` is: the component's global `fetch` when it is
   *  read, by default. */
  fetch?: typeof fetch;
}

function notAvailable(call: string): string {
  return `\`${call}\` is not available to a WebAssembly module yet`;
}

function refuse(call: string): never {
  throw new Error(notAvailable(call));
}

function loggingTo(log: ComponentAdapterOptions['log']): ModuleLog {
  const at =
    (level: ComponentLogLevel) =>
    (message: string, meta?: Record<string, unknown>): void =>
      log(level, meta === undefined ? message : `${message} ${JSON.stringify(meta)}`);
  return { debug: at('debug'), info: at('info'), warn: at('warn'), error: at('error') };
}

/**
 * The `adapter` export of a component built from `definition`, an adapter or
 * a set of plugins: the interface's name is the wire's, and either kind
 * answers through it. `handle` never
 * throws: an error escaping it traps the component, and the host then never
 * sees its message, so a trap means a real crash only. A malformed envelope is
 * answered as the protocol's error envelope, as a served module answers it.
 */
export function componentAdapter(
  definition: ModuleDefinition,
  options: ComponentAdapterOptions,
): { handle(tenant: string, envelope: string): Promise<string> } {
  const host: EnvelopeHost = {
    fetch: (input, init) => (options.fetch ?? fetch)(input, init),
    log: loggingTo(options.log),
    files: refusingFiles(notAvailable('files')),
    kv: refusingKv(notAvailable('kv')),
    identities: refusingIdentities(notAvailable('identities')),
    pluginAnswers: { invalidatePluginAnswers: async () => refuse('host.invalidatePluginAnswers') },
    models: refusingModels(notAvailable('models')),
    ocr: { emptyBecause: notAvailable('ocr'), read: async () => refuse('ocr') },
    records: refusingRecords(notAvailable('records')),
    browser: { module: '(none)', emptyBecause: notAvailable('browser'), withPage: async () => refuse('browser') },
  };
  return {
    async handle(tenant, envelope) {
      startDrawing();
      let parsed: unknown;
      try {
        parsed = JSON.parse(envelope);
      } catch (error) {
        return JSON.stringify(malformedRequest(error).body);
      }
      try {
        const part = takeHostPart(parsed);
        const baseUrlOverride = part !== undefined ? part.baseUrlOverride : options.baseUrlOverride?.();
        const called = part === undefined ? host : { ...host, fetch: fetchAs(part.call, host.fetch) };
        const lent = baseUrlOverride === undefined ? called : { ...called, baseUrlOverride };
        const answer = await answerEnvelope(definition, { tenant, envelope: parsed }, lent);
        return JSON.stringify(answer.body);
      } catch (error) {
        return JSON.stringify(errorAnswer('handle', error));
      }
    },
  };
}
