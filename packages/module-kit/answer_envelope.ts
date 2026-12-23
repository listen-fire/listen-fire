// The one dispatcher: an adapter protocol 2 envelope in, the module's answer
// out. The process transport (`module_server.ts`) and a WebAssembly component
// (`component_entry.ts`) both answer through it, so they answer the same
// envelope the same way. What differs is only what each can lend the module:
// the `EnvelopeHost`. Each request builds the module afresh over a context
// made from that request — its credential (the envelope's), its settings — so
// nothing of one call outlives it. A credential the module changes
// (`ctx.credential.update`) rides back as the answer's `credentialUpdate`, on
// a failure too.

import { BUDGET_SPENT_CODE, METHODS, WRITE_MAY_HAVE_APPLIED_CODE, type MethodName, type RpcResponseShape, type WireCostLineShape } from 'engine-contracts';
import type { BrowserSlot } from 'module-runtime/browser';

import type { CredentialFields, AnyModuleDefinition, ModuleCredential, LentFiles, ModuleIdentities, ModuleKv, ModuleLog, ModuleModels, ModuleOcr, ModulePluginAnswers, ModuleRecords, ModuleSpend } from './define';

import { limitedFetch } from './host_limits';
import type { ModelsFor } from './host_models';
import { lentContext, noCredential } from './in_process';
import { loadedModule, moduleManifest, type LoadedModule } from './manifest';
import type { ServedFile } from './served_files';
import { answerAdapterRequest, checkEnvelope, errorAnswer, errorEnvelope, type CheckedRequest, type ProtocolAnswer, type StoredSource } from './adapter_protocol';

/** What the transport lends the module for one call. */
export interface EnvelopeHost {
  /** The module's `ctx.fetch` before the limits door wraps it. */
  fetch: typeof fetch;
  log: ModuleLog;
  files: LentFiles;
  kv: ModuleKv;
  identities?: ModuleIdentities;
  /** Given each call's spend, so a host door's cost is charged to the call. */
  models?: ModuleModels | ModelsFor;
  browser?: BrowserSlot;
  ocr?: ModuleOcr | ((spend: ModuleSpend) => ModuleOcr);
  records?: ModuleRecords;
  pluginAnswers?: ModulePluginAnswers;
  baseUrlOverride?: string;
  /** Construction arguments for every call; a call's own `settings` are laid over them. */
  constructionArgs?: Readonly<Record<string, string>>;
  /** Hold a resolved file's bytes for one fetch, and say its URL. Absent: a
   *  file without a URL of its own is not served. */
  exposeFile?: (file: ServedFile) => string;
  /** Store the bytes a module answers `resolveFileRef` with, and say the
   *  stored file's value. Absent: such an answer is refused by name. */
  storeFile?: (file: StoredSource) => Promise<unknown>;
}

/** The request's one credential as the module reads it; an update is
 *  collected for the answer. The name it carries is the declared alternative
 *  it fills. */
function requestCredential(
  definition: AnyModuleDefinition,
  request: CheckedRequest,
  updates: Map<string, Record<string, string>>,
): ModuleCredential {
  const carried = request.credential;
  if (carried === undefined) {
    return noCredential(
      definition.credentials.length === 0 ? `module ${definition.name} declares no credential` : `module ${definition.name}: the request carried no credential`,
    );
  }
  if (!definition.credentials.some((declared) => declared.name === carried.name)) {
    return noCredential(`module ${definition.name} declares no credential "${carried.name}"`);
  }
  let fields: CredentialFields = { ...carried.fields };
  return {
    name: carried.name,
    fields: async () => fields,
    update: async (changed) => {
      fields = { ...fields, ...changed };
      updates.set(carried.name, { ...(updates.get(carried.name) ?? {}), ...changed });
    },
  };
}

/** The module's own methods (beyond an adapter's), answered from its instance. */
async function answerModuleMethod(loaded: LoadedModule, request: CheckedRequest): Promise<ProtocolAnswer | null> {
  const { method, params } = request;
  const run = async (call: () => Promise<unknown>): Promise<ProtocolAnswer> => {
    try {
      const result = await call();
      return { status: 200, body: { ok: true, result: result ?? null } };
    } catch (err) {
      return { status: 200, body: errorAnswer(method, err) };
    }
  };
  const missing = (): ProtocolAnswer => ({
    status: 200,
    body: errorEnvelope('method_not_implemented', `Module ${loaded.definition.name} does not implement "${method}".`, false),
  });
  const { instance } = loaded;
  switch (method) {
    case 'refreshCredential': {
      const refresh = instance.refreshCredential;
      return refresh === undefined ? missing() : run(() => Reflect.apply(refresh, instance, []));
    }
    case 'invokePlugin': {
      if (loaded.kind !== 'plugin') return missing();
      const invocation = METHODS.invokePlugin.params.parse(params);
      return run(() => loaded.instance.invokePlugin(invocation));
    }
    case 'poll': {
      if (loaded.kind !== 'adapter' || loaded.instance.poll === undefined) return missing();
      const poll = loaded.instance.poll;
      const input = METHODS.poll.params.parse(params);
      return run(() => Reflect.apply(poll, loaded.instance, [input]));
    }
    case 'runPeriodic': {
      if (loaded.kind !== 'adapter' || loaded.instance.runPeriodic === undefined) return missing();
      const runPeriodic = loaded.instance.runPeriodic;
      const input = METHODS.runPeriodic.params.parse(params);
      return run(async () => {
        await Reflect.apply(runPeriodic, loaded.instance, [input]);
        return null;
      });
    }
    default:
      return null;
  }
}

const MODULE_METHODS: ReadonlySet<MethodName> = new Set<MethodName>(['refreshCredential', 'invokePlugin', 'poll', 'runPeriodic']);

const WRITE_METHODS: ReadonlySet<MethodName> = new Set<MethodName>(['createRecord', 'updateRecord', 'deleteRecord', 'linkRecords', 'unlinkRecords']);

/** A write that sent its vendor a request and then had a model ask refused may have landed: a resumed run would send it again, so it is not answered as a budget refusal. */
function writeAfterRequestsMayHaveApplied(method: MethodName, body: RpcResponseShape, requests: number): RpcResponseShape {
  if (body.ok || body.error.code !== BUDGET_SPENT_CODE || requests === 0 || !WRITE_METHODS.has(method)) return body;
  return { ...body, error: { ...body.error, code: WRITE_MAY_HAVE_APPLIED_CODE } };
}

/** One request that already passed `checkEnvelope`, answered by the module built for it. */
export async function answerCheckedRequest(
  definition: AnyModuleDefinition,
  call: { tenant: string; request: CheckedRequest },
  host: EnvelopeHost,
): Promise<ProtocolAnswer> {
  const { tenant, request } = call;
  const updates = new Map<string, Record<string, string>>();
  const credential = requestCredential(definition, request, updates);
  const costs: WireCostLineShape[] = [];
  let requests = 0;
  const spend: ModuleSpend = { charge: (line) => void costs.push(line) };
  const models = typeof host.models === 'function' ? host.models(spend, { tenant, ...(request.budget !== undefined ? { budget: request.budget } : {}) }) : host.models;
  const ocr = typeof host.ocr === 'function' ? host.ocr(spend) : host.ocr;
  const constructionArgs = { ...(host.constructionArgs ?? {}), ...(request.settings ?? {}) };
  let loaded: LoadedModule;
  try {
    loaded = loadedModule(
      definition,
      lentContext({
        tenant,
        credential,
        spend,
        fetch: limitedFetch(host.fetch, request.hostLimits, { onRequest: () => void (requests += 1) }),
        log: host.log,
        files: host.files,
        kv: host.kv,
        ...(host.identities !== undefined ? { identities: host.identities } : {}),
        ...(models !== undefined ? { models } : {}),
        ...(host.browser !== undefined ? { browser: host.browser } : {}),
        ...(ocr !== undefined ? { ocr } : {}),
        ...(host.records !== undefined ? { records: host.records } : {}),
        ...(host.pluginAnswers !== undefined ? { pluginAnswers: host.pluginAnswers } : {}),
        ...(host.baseUrlOverride !== undefined ? { baseUrlOverride: host.baseUrlOverride } : {}),
        constructionArgs,
        ...(request.inbound !== undefined ? { inboundUrl: request.inbound.url } : {}),
        validateResults: false,
      }),
    );
  } catch (err) {
    return { status: 200, body: { ...errorAnswer(request.method, err), requests } };
  }

  const { exposeFile, storeFile } = host;
  const answered =
    request.method === 'manifest'
      ? { status: 200, body: { ok: true as const, result: moduleManifest(loaded) } }
      : MODULE_METHODS.has(request.method)
        ? await answerModuleMethod(loaded, request)
        : loaded.kind === 'adapter'
          ? await answerAdapterRequest(
              {
                adapter: loaded.instance,
                manifest: () => moduleManifest(loaded),
                ...(exposeFile !== undefined ? { exposeFile } : {}),
                ...(storeFile !== undefined ? { storeFile } : {}),
              },
              request,
            )
          : null;
  const made: RpcResponseShape =
    answered?.body ?? errorEnvelope('method_not_implemented', `Module ${definition.name} does not implement "${request.method}".`, false);
  const body = writeAfterRequestsMayHaveApplied(request.method, made, requests);
  const status = answered?.status ?? 200;
  // Stated on every answer, 0 included: a module that sent none says so, and the host need not guess.
  const withCost: RpcResponseShape = { ...body, ...(costs.length === 0 ? {} : { cost: costs }), requests };
  const changed = updates.get(credential.name);
  if (changed === undefined) return { status, body: withCost };
  return { status, body: { ...withCost, credentialUpdate: { name: credential.name, fields: changed } } };
}

/** An envelope as it came off its transport (parsed JSON), checked and answered. */
export async function answerEnvelope(
  definition: AnyModuleDefinition,
  call: { tenant: string; envelope: unknown },
  host: EnvelopeHost,
): Promise<ProtocolAnswer> {
  const checked = checkEnvelope(call.envelope);
  if (!checked.ok) return checked.answer;
  return answerCheckedRequest(definition, { tenant: call.tenant, request: checked.request }, host);
}
