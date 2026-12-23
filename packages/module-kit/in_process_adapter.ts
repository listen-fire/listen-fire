// An adapter or plugin module loaded in this process, called directly with no
// wire between. Split from `in_process.ts` because that file's helpers are
// bundled into components, which have no Node: this one counts a write's
// requests per call, and so reaches `node:async_hooks`.

import { AsyncLocalStorage } from 'node:async_hooks';

import { BUDGET_SPENT_MESSAGE, METHODS, thrownMessage, type WireBudgetShape, type ArrivalsCapability, type MethodName, type WireManifestResultShape } from 'engine-contracts';
import type { Adapter } from 'module-runtime/adapter';
import { stepCallBudget } from 'module-runtime/step_call';

import type { AdapterModuleDefinition, ModuleCreation, ModuleDefinition, ModuleModels, ModuleSpend, PluginAnswer, PluginInvocation, PluginModuleDefinition, PollEdgeAnswer, PollEdgeInput } from './define';

import { checkFileLimits } from './file_limits';
import { ModelBudgetSpentError, type ModelsFor } from './host_models';
import { ModuleAnswerInvalid, moduleContext, type ContextHost, type ModuleHost } from './in_process';
import { moduleManifest, type LoadedModule } from './manifest';
import { fetchWithoutStreamedBodies } from './request_body';
import { budgetRefusalMayHaveApplied, isWriteMethod } from './write_after_requests';
import { WriteMayHaveAppliedError } from './write_outcome';

/** Methods whose in-process answer is the wire's answer. The paged ones
 *  stream in process, `resolveFileRef` answers bytes rather than a URL, and
 *  `awaitKeys` lives on `arrivals`, so those cross differently (`awaitKeys`
 *  is validated on its capability). */
const VALIDATED_METHODS: ReadonlySet<string> = new Set<MethodName>([
  'listEntryPoints',
  'describe',
  'edgesFrom',
  'resolveEntity',
  'getFieldValue',
  'getRelated',
  'preprocessInbound',
  'listEventTypes',
  'createRecord',
  'updateRecord',
  'deleteRecord',
  'linkRecords',
  'unlinkRecords',
  'ensureEventSubscription',
  'removeEventSubscription',
  'refreshEventSubscription',
  'readRecord',
  'translateFilter',
  'getDedupRules',
  'describeOpaqueId',
  'invokeFieldFunction',
  'poll',
  'checkInbound',
  'runPeriodic',
  'invokePlugin',
]);

function isValidatedMethod(name: string): name is MethodName {
  return VALIDATED_METHODS.has(name);
}

/** Check one answer as the wire would carry it (JSON, `undefined` as `null`). */
function validated<T>(module: string, method: MethodName, answer: T): T {
  const onWire: unknown = answer === undefined ? null : JSON.parse(JSON.stringify(answer));
  const parsed = METHODS[method].result.safeParse(onWire);
  if (!parsed.success) {
    const issue = parsed.error.issues[0];
    throw new ModuleAnswerInvalid(module, method, issue ? `${issue.path.join('.') || '(result)'}: ${issue.message}` : 'invalid');
  }
  return answer;
}

/** The adapter, each answer validated on its way out. */
function validatingAdapter(module: string, adapter: Adapter): Adapter {
  return new Proxy(adapter, {
    get(target, property, receiver) {
      const member: unknown = Reflect.get(target, property, receiver);
      if (property === 'arrivals' && target.arrivals !== undefined) return validatingArrivals(module, target.arrivals);
      if (typeof property !== 'string' || typeof member !== 'function' || !isValidatedMethod(property)) return member;
      return async (...args: unknown[]) => validated(module, property, await Reflect.apply(member, target, args));
    },
  });
}

function validatingArrivals(module: string, arrivals: ArrivalsCapability): ArrivalsCapability {
  return { awaitKeys: async (input) => validated(module, 'awaitKeys', await arrivals.awaitKeys(input)) };
}

/** The requests the call running now has sent its vendor, through the context's `fetch`. */
const callRequests = new AsyncLocalStorage<{ requests: number }>();

/** Counts each request a call sends, as the served path counts them (`answerCheckedRequest`): the count is the call's own, however many calls share the instance. */
function countingFetch(fetchImpl: typeof fetch): typeof fetch {
  return (input, init) => {
    const call = callRequests.getStore();
    if (call !== undefined) call.requests += 1;
    return fetchImpl(input, init);
  };
}

function isBudgetRefusal(error: unknown): boolean {
  return error instanceof ModelBudgetSpentError || (typeof error === 'object' && error !== null && Reflect.get(error, 'name') === 'ModelBudgetSpentError');
}

/** The adapter, a write that sent a request and then had a model ask refused answered as one that may have applied: the served path's answer, by the same decision. */
function countingWrites(adapter: Adapter): Adapter {
  return new Proxy(adapter, {
    get(target, property, receiver) {
      const member: unknown = Reflect.get(target, property, receiver);
      if (typeof property !== 'string' || typeof member !== 'function' || !isWriteMethod(property)) return member;
      return async (...args: unknown[]) => {
        const call = { requests: 0 };
        try {
          return await callRequests.run(call, () => Reflect.apply(member, target, args));
        } catch (error) {
          if (isBudgetRefusal(error) && budgetRefusalMayHaveApplied(property, call.requests)) throw new WriteMayHaveAppliedError(thrownMessage(error), { cause: error });
          throw error;
        }
      };
    },
  });
}

/** What a step's call may still spend on its model asks, and the models lent it. The figure is the one `inStepCall` set for the call, so each call has its own; a served module's models door keeps no account either, and refuses on the figure each ask carries. */
interface CallModels {
  account: { left: number | null };
  models: ModuleModels;
}

const modelsOfCalls = new WeakMap<object, CallModels>();

/** The host's models for a module in process: each ask carries the step call's figure less what the call's earlier asks cost (the host's `ModelsFor` does that), and an ask at zero or less is refused in listen-fire's words without asking the host, as the models door of a served module refuses it. An ask made outside a step has no figure and is asked as it is. */
function modelsPerStepCall(lend: ModelsFor, host: { tenant: string; spend?: ModuleSpend }): ModuleModels {
  const spend = host.spend ?? { charge: () => undefined };
  const forCall = (): ModuleModels => {
    const budget = stepCallBudget();
    if (budget === undefined) return lend(spend, { tenant: host.tenant });
    const call = modelsOfCalls.get(budget) ?? lentTo(budget);
    if (call.account.left !== null && call.account.left <= 0) throw new ModelBudgetSpentError(BUDGET_SPENT_MESSAGE);
    return call.models;
  };
  const lentTo = (budget: WireBudgetShape): CallModels => {
    const account = { left: budget.remainingMicrodollars };
    const models = lend(
      {
        charge: (line) => {
          spend.charge(line);
          if (account.left !== null) account.left -= line.microdollars;
        },
      },
      { tenant: host.tenant, budget },
    );
    const made = { account, models };
    modelsOfCalls.set(budget, made);
    return made;
  };
  return { chat: (input) => forCall().chat(input), chatStructured: (input) => forCall().chatStructured(input) };
}

function contextHost(host: ModuleHost): ContextHost {
  const { models, ...rest } = host;
  return typeof models === 'function' ? { ...rest, models: modelsPerStepCall(models, host) } : { ...rest, ...(models !== undefined ? { models } : {}) };
}

export interface InProcessAdapterModule {
  adapter: Adapter;
  manifest: WireManifestResultShape;
  /** Present when the module declares `poll`: a listen's poll, or (2.6) an edge's. */
  poll?(input: PollEdgeInput): Promise<PollEdgeAnswer>;
  /** Present when the module declares `periodic`. */
  runPeriodic?(name: string): Promise<void>;
}

/** Each definition's manifest, checked the first time it is loaded: a host
 *  loads a module per install, and its declarations do not change between. */
const manifests = new WeakMap<ModuleDefinition, WireManifestResultShape>();

function checkedManifest(loaded: LoadedModule): WireManifestResultShape {
  const known = manifests.get(loaded.definition);
  if (known !== undefined) return known;
  const manifest = moduleManifest(loaded);
  manifests.set(loaded.definition, manifest);
  return manifest;
}

/** The state store goes only to a definition that keeps state (one that names the package whose state it keeps), and the file store only to one that moves files. */
function creationOf(definition: ModuleDefinition, host: ModuleHost): ModuleCreation {
  const keepsState = definition.statePackage !== undefined;
  const movesFiles = definition.movesFiles === true;
  return {
    ...(keepsState && host.moduleState !== undefined ? { moduleState: host.moduleState } : {}),
    ...(movesFiles && host.fileStore !== undefined ? { fileStore: host.fileStore } : {}),
    ...(movesFiles && host.fileLimits !== undefined ? { fileLimits: host.fileLimits } : {}),
  };
}

/** Load an adapter module in process, over the host's context. */
export function adapterInProcess(definition: AdapterModuleDefinition, host: ModuleHost): InProcessAdapterModule {
  if (host.fileLimits !== undefined) checkFileLimits(host.fileLimits);
  const instance = definition.create(moduleContext({ ...contextHost(host), fetch: countingFetch(host.fetch ?? fetchWithoutStreamedBodies(fetch)) }), creationOf(definition, host));
  const manifest = checkedManifest({ kind: 'adapter', definition, instance });
  const check = <T>(method: MethodName, answer: T): T => (host.validateResults ? validated(definition.name, method, answer) : answer);
  const { poll, runPeriodic } = instance;
  return {
    adapter: countingWrites(host.validateResults ? validatingAdapter(definition.name, instance) : instance),
    manifest,
    ...(poll !== undefined
      ? { poll: async (input: PollEdgeInput) => check('poll', await Reflect.apply(poll, instance, [input])) }
      : {}),
    ...(runPeriodic !== undefined
      ? {
          runPeriodic: async (name: string) => {
            check('runPeriodic', await Reflect.apply(runPeriodic, instance, [{ name }]));
          },
        }
      : {}),
  };
}

export interface InProcessPluginModule {
  manifest: WireManifestResultShape;
  invoke(input: PluginInvocation): Promise<PluginAnswer>;
}

/** Load a plugin module in process, over the host's context. */
export function pluginsInProcess(definition: PluginModuleDefinition, host: ModuleHost): InProcessPluginModule {
  const instance = definition.create(moduleContext(contextHost(host)), creationOf(definition, host));
  const manifest = checkedManifest({ kind: 'plugin', definition, instance });
  return {
    manifest,
    invoke: async (input) => {
      const answer = await instance.invokePlugin(input);
      return host.validateResults ? validated(definition.name, 'invokePlugin', answer) : answer;
    },
  };
}
