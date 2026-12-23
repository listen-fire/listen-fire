// The plugin modules of an embedded host: modules that offer functions, not records. A program calls
// one as it calls a function, and the engine reaches it through `llm.transforms`. What a function
// answers is the engine's own `TransformInvocationResult`; a file it made is kept by the host's file
// store and put in `data` under the member the function named it by, as `listen-fire` puts it.

import { pluginProgramName, type WireManifestResultShape } from 'engine-contracts';
import type { PluginSpec } from '@listen-fire/movement-lang';
import { CHUNK_BYTES, fileLimitsOf, inStepCall, ModelBudgetSpentError, pluginSpecsOfManifest, type FileLimits, type InProcessPluginModule, type LentFiles, type ModuleFileStore, type PluginAnswer, type PluginInvocation, type PluginModuleDefinition } from 'module-kit';
import { BudgetExhausted, metered } from 'movement-engine/public/models';
import type { EngineHost } from 'movement-engine/public/host';
import { pluginKey } from '@listen-fire/movement-lang';

import { shown } from './installed_lock';

/** A plugin module the host runs, by its package's name (`@lf/pdf`). */
export interface PackagedPlugin {
  plugin: PluginModuleDefinition<LentFiles>;
  package: string;
}

/** One function a plugin module offers: what a program calls it by, and the module that serves it. */
export interface PluginEntry {
  /** The catalog's key for it: the module's own package (its manifest's, not the name the host was given) and the name a program spells. */
  key: string;
  /** The name the module registers it under. */
  name: string;
  /** The package the host was given the module under. */
  package: string;
  definition: PluginModuleDefinition<LentFiles>;
}

/** Every function the modules offer, by catalog key. Two modules offering one function, or a module that declares a credential, refuse the host by name. */
export function pluginTable(packaged: readonly PackagedPlugin[]): Map<string, PluginEntry> {
  const table = new Map<string, PluginEntry>();
  for (const { plugin, package: held } of packaged) {
    if (plugin.credentials.length > 0) throw new Error(`${shown(held)} declares a credential, and this host runs plugin modules that declare none`);
    const package_ = plugin.package ?? plugin.name;
    const names = plugin.declared?.plugins.map((declared) => declared.name) ?? plugin.plugins.map(({ signature }) => signature.name);
    for (const name of names) {
      const key = pluginKey(package_, pluginProgramName(name));
      const earlier = table.get(key);
      if (earlier !== undefined) throw new Error(`two modules offer the plugin "${shown(key)}": ${shown(earlier.package)} and ${shown(held)}. Keep one of them.`);
      table.set(key, { key, name, package: held, definition: plugin });
    }
  }
  return table;
}

/** What the catalog lists for each function: the spec the module's manifest holds, as it is, filed as the tool files it (under the key, tagged with the module's package and the name a program spells). */
export function catalogPlugins(manifests: Iterable<Pick<WireManifestResultShape, 'plugins'>>): Record<string, PluginSpec> {
  const listed: Record<string, PluginSpec> = {};
  for (const manifest of manifests) {
    for (const [programName, spec] of Object.entries(pluginSpecsOfManifest(manifest))) {
      listed[pluginKey(spec.package, programName)] = { ...spec, name: programName };
    }
  }
  return listed;
}

/** The entry a run's call names: its catalog key, or a bare name that one function carries, as `listen-fire` reads it. */
function entryOf(table: ReadonlyMap<string, PluginEntry>, plugin: string): PluginEntry {
  const keyed = table.get(plugin);
  if (keyed !== undefined) return keyed;
  const bare = pluginProgramName(plugin);
  const named = [...table.values()].filter((entry) => pluginProgramName(entry.name) === bare);
  const [only, ...others] = named;
  if (only === undefined) throw new Error(`plugin "${shown(plugin)}" cannot run: no plugin module in this host serves it`);
  if (others.length > 0) throw new Error(`plugin "${shown(plugin)}" is served by more than one module (${named.map((entry) => shown(entry.package)).join(', ')}): import the module you mean`);
  return only;
}

const BASE64 = /^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/;

interface MadeFile {
  member: string;
  name: string;
  contentType: string;
  bytes: Uint8Array;
}

/** Each file the answer carries, read and held to the limit before any is stored. */
function filesMade(input: { entry: PluginEntry; files: NonNullable<PluginAnswer['files']>; limits: FileLimits }): MadeFile[] {
  const { entry, files, limits } = input;
  return Object.entries(files).map(([member, file]) => {
    if (!BASE64.test(file.base64)) throw new Error(`${shown(entry.package)} answered the file "${shown(member)}" with bytes that are not base64`);
    const bytes = Buffer.from(file.base64, 'base64');
    const name = file.name ?? 'plugin-file';
    if (bytes.length > limits.fileBytes) throw new Error(`the file "${shown(name)}" is over the limit of ${limits.fileBytes} bytes`);
    return { member, name, contentType: file.contentType ?? 'application/octet-stream', bytes };
  });
}

async function* chunked(bytes: Uint8Array): AsyncGenerator<Uint8Array> {
  for (let at = 0; at < bytes.length; at += CHUNK_BYTES) yield bytes.subarray(at, at + CHUNK_BYTES);
}

/** The files stored for `tenant`, each as the file value it answers; one that fails takes back those stored before it. */
async function stored(input: { made: readonly MadeFile[]; store: ModuleFileStore; tenant: string }): Promise<Array<[string, Awaited<ReturnType<ModuleFileStore['store']>>]>> {
  const { made, store, tenant } = input;
  const kept: Array<[string, Awaited<ReturnType<ModuleFileStore['store']>>]> = [];
  try {
    for (const { member, name, contentType, bytes } of made) {
      kept.push([member, await store.store({ tenant, name, contentType, size: bytes.length, body: chunked(bytes) })]);
    }
  } catch (error) {
    await Promise.allSettled(kept.map(([, file]) => store.remove({ tenant, file })));
    throw error;
  }
  return kept;
}

/**
 * The engine's `llm.transforms` over the plugin modules of one tenant's run. The call is metered under
 * the run's budget, and carries it to the module as a step's call does (`inStepCall`); the function's own
 * `costMicrodollars` is a cost line under `plugin:<key>`. A model ask the module made that the door refused
 * past that budget answers the engine the budget's refusal, with what the call spent, as listen-fire answers it.
 */
export function pluginInvoker(input: {
  table: ReadonlyMap<string, PluginEntry>;
  tenant: string;
  instanceOf(entry: PluginEntry): InProcessPluginModule;
  fileStore: ModuleFileStore | undefined;
  fileLimits: Partial<FileLimits> | undefined;
  /** Runs each call where it is made, as the adapters' `around` runs theirs: the origin decides what the call is lent (files, state). */
  around: <T>(call: () => T) => T;
}): EngineHost['llm']['transforms'] {
  const { table, tenant, instanceOf, fileStore, around } = input;
  const limits = fileLimitsOf(input.fileLimits);
  return {
    invoke: (request) =>
      metered(request, async ({ plugin, config, extractedContext }) => {
        const entry = entryOf(table, plugin);
        const invocation: PluginInvocation = { name: entry.name, config, extractedContext };
        const answer = await around(() => inStepCall(request.budget, () => instanceOf(entry).invoke(invocation))).catch((error: unknown) => {
          // The meter's lines, the asks the door answered before it refused, ride the refusal (`withSpendMeter`).
          throw error instanceof ModelBudgetSpentError ? new BudgetExhausted([]) : error;
        });
        const data: Record<string, unknown> = { ...answer.data };
        if (answer.files !== undefined && Object.keys(answer.files).length > 0) {
          if (fileStore === undefined) throw new Error(`${shown(entry.package)} answered a file, and this host was given no file store (fileStore)`);
          const made = filesMade({ entry, files: answer.files, limits });
          for (const [member, file] of await stored({ made, store: fileStore, tenant })) data[member] = file;
        }
        return {
          ...(answer.text !== undefined ? { text: answer.text } : {}),
          ...(Object.keys(data).length > 0 ? { data } : {}),
          ...(answer.records !== undefined ? { records: answer.records } : {}),
          ...(answer.outcome !== undefined ? { outcome: answer.outcome } : {}),
          ...(answer.warnings !== undefined ? { warnings: answer.warnings } : {}),
          ...(answer.costMicrodollars !== undefined ? { cost: [{ source: `plugin:${plugin}`, microdollars: answer.costMicrodollars }] } : {}),
        };
      }),
  };
}
