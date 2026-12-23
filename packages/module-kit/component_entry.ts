// The entry a WebAssembly component built from a module exports: the same
// dispatcher a served module answers through (`answer_envelope.ts`), over what
// a component can lend today, which is `fetch` and `log`. The component's own
// file installs the globals (`component/globals.ts`) and passes the host's
// `log` import, so this file loads in plain Node too.

import { declaresFileStreams, type AnyModuleDefinition, type ModuleLog } from './define';
import { answerEnvelope, type EnvelopeHost } from './answer_envelope';
import { refusingRecords } from './host_records';
import { refusingFiles, refusingIdentities, refusingKv, refusingModels } from './in_process';
import { modelsAsking } from './host_models';
import { errorAnswer, malformedRequest, type StoredSource } from './adapter_protocol';
import { CALL_MEMBER, lentToCall } from './component/call';
import { startDrawing } from './component/random';
import { filesOverHandle, type CallFilesImports } from './component/files';
import { kvOverHandle, type CallCtx } from './component/state';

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
  /** The host's `call-files` import, for a module that declares `"files"`:
   *  `import * as files from 'lf:module/call-files@0.1.0'`. A module that
   *  declares it passes it to `componentScopedAdapter`, and only there. */
  files?: CallFilesImports;
  /** The `call` of the host's `host-models` import, for a module that declares
   *  `"models"`: `import { call } from 'lf:module/host-models@0.1.0'`. The host's
   *  door answers each call's cost, which is charged to the call's answer. */
  models?: (request: string) => Promise<string>;
}

function notAvailable(call: string): string {
  return `\`${call}\` is not available to a WebAssembly module yet`;
}

const WITHOUT_FILE_STREAMS = 'this module is defined without file streams: define it with defineFilesModule';

async function storingWithoutFiles(): Promise<never> {
  throw new Error('this component was built without the files import: declare "files" in lf.capabilities and pass `files` to componentScopedAdapter');
}

async function refusingStore(): Promise<never> {
  throw new Error(WITHOUT_FILE_STREAMS);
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

/** The models a call is lent: the host's import when the module declares `models`, else a refusal by name.
 *  Each ask names `call`, the id the host lent the call, so the host can refuse an ask of a call that has ended. */
function modelsOf(definition: AnyModuleDefinition, options: ComponentAdapterOptions, call?: string): NonNullable<EnvelopeHost['models']> {
  const ask = options.models;
  if (ask === undefined) {
    return refusingModels(`${definition.name} asked for a model but does not declare models in lf.capabilities. (MODULE_CAPABILITY_NOT_LENT)`);
  }
  const asking = modelsAsking(async (request) => {
    try {
      return JSON.parse(await ask(JSON.stringify(call === undefined ? request : { ...request, [CALL_MEMBER]: call })));
    } catch (refused) {
      // The import throws the host's text as an Error's message; anything else is made one.
      throw refused instanceof Error ? refused : new Error(String(refused));
    }
  });
  return (spend, lent) => asking(spend, lent.budget);
}

/** What a component lends a call besides the handle: every door but `kv`,
 *  which a component without a handle refuses. */
function lentDoors(definition: AnyModuleDefinition, options: ComponentAdapterOptions): EnvelopeHost {
  return {
    fetch: (input, init) => (options.fetch ?? fetch)(input, init),
    log: loggingTo(options.log),
    files: refusingFiles(declaresFileStreams(definition) ? notAvailable('files') : WITHOUT_FILE_STREAMS),
    kv: refusingKv(notAvailable('kv')),
    identities: refusingIdentities(notAvailable('identities')),
    pluginAnswers: { invalidatePluginAnswers: async () => refuse('host.invalidatePluginAnswers') },
    models: modelsOf(definition, options),
    ocr: { emptyBecause: notAvailable('ocr'), read: async () => refuse('ocr') },
    records: refusingRecords(notAvailable('records')),
    browser: { module: '(none)', emptyBecause: notAvailable('browser'), withPage: async () => refuse('browser') },
  };
}

/** One call's answer, never a throw: an error escaping `handle` traps the
 *  component, and the host then never sees its message, so a trap means a real
 *  crash only. A malformed envelope is answered as the protocol's error
 *  envelope, as a served module answers it. */
async function answerCall(definition: AnyModuleDefinition, options: ComponentAdapterOptions, host: EnvelopeHost, call: { tenant: string; envelope: string }): Promise<string> {
  startDrawing();
  let parsed: unknown;
  try {
    parsed = JSON.parse(call.envelope);
  } catch (error) {
    return JSON.stringify(malformedRequest(error).body);
  }
  try {
    const { call: id, ...lentCall } = lentToCall(parsed, { fetch: host.fetch, ...(options.baseUrlOverride !== undefined ? { unlentBaseUrl: options.baseUrlOverride } : {}) });
    const lent = { ...host, ...lentCall, ...(id !== undefined ? { models: modelsOf(definition, options, id) } : {}) };
    const answer = await answerEnvelope(definition, { tenant: call.tenant, envelope: parsed }, lent);
    return JSON.stringify(answer.body);
  } catch (error) {
    return JSON.stringify(errorAnswer('handle', error));
  }
}

/**
 * The `adapter` export of a component built from `definition`, an adapter or
 * a set of plugins: the interface's name is the wire's, and either kind
 * answers through it. `handle` never throws (see `answerCall`).
 */
export function componentAdapter(
  definition: AnyModuleDefinition,
  options: ComponentAdapterOptions,
): { handle(tenant: string, envelope: string): Promise<string> } {
  const host = lentDoors(definition, options);
  return { handle: (tenant, envelope) => answerCall(definition, options, host, { tenant, envelope }) };
}

/**
 * The `scoped-adapter` export of a component that keeps state: as
 * `componentAdapter`, but the host lends each call a handle, and `ctx.kv` is
 * that handle's state.
 */
export function componentScopedAdapter(
  definition: AnyModuleDefinition,
  options: ComponentAdapterOptions,
): { handle(cx: CallCtx, tenant: string, envelope: string): Promise<string> } {
  const host = lentDoors(definition, options);
  return {
    handle: (cx, tenant, envelope) => {
      const imports = options.files;
      if (!declaresFileStreams(definition)) return answerCall(definition, options, { ...host, kv: kvOverHandle(cx), storeFile: refusingStore }, { tenant, envelope });
      if (imports === undefined) return answerCall(definition, options, { ...host, kv: kvOverHandle(cx), storeFile: storingWithoutFiles }, { tenant, envelope });
      const files = filesOverHandle(cx, imports);
      const storeFile = (file: StoredSource) => files.put(file.source, { name: file.name, contentType: file.contentType, ...(file.size !== undefined ? { size: file.size } : {}) });
      return answerCall(definition, options, { ...host, files, kv: kvOverHandle(cx), storeFile }, { tenant, envelope });
    },
  };
}
