// A module built as a WebAssembly component, loaded in this process as an
// ordinary adapter: the same file `listen-fire` runs. jco turns the component
// into JavaScript in memory (once per file, for the process's life), and one
// instance of it serves every tenant and call, calls overlapping on it as its
// `handle` waits (JSPI). Each adapter method a host calls becomes one adapter
// protocol envelope handed to `handle`, carrying the connection's credential and
// settings; the answer comes back as the method's result, or as the error the
// module threw. A trap answers its call as a crashed module, and the next call
// starts a fresh instance. What the component reaches outside itself is in
// `component_imports.ts`.
//
// Loading needs Node's WebAssembly JSPI (`WebAssembly.Suspending`), unflagged
// from Node 24.20. Nothing is installed or written while loading: jco
// transpiles without its optimiser, the only step of it that writes files.

import { createHash, randomUUID } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { basename, resolve } from 'node:path';
import { Readable } from 'node:stream';
import { pathToFileURL } from 'node:url';

import {
  BUDGET_SPENT_MESSAGE,
  CREDENTIAL_REFUSED_CODE,
  HostModelPricedAnswer,
  HostModelRequest,
  METHODS,
  PROTOCOL_VERSION,
  RpcResponse,
  fileDescriptorOf,
  isFileValue,
  isPlainObject,
  protocolStanding,
  triggerTypeSchema,
  unsupportedAssociation,
  wireFileRef,
  type AdapterManifest,
  type ExternalRecordRef,
  type HostModelPricedAnswerShape,
  type HostModelRequestShape,
  type MethodName,
  type ParentAssociation,
  type UpdateResult,
  type WireManifestResultShape,
} from 'engine-contracts';
import { LANGUAGE_VERSION } from 'movement-lang';
import { DECLARATION_REFUSED, refuseDeclarations, refuseKeyInSettings, refuseTokenUpdate, sentFields, type TokenSettings } from 'module-runtime/secrets/jwt_bearer';
import { CLIENT_ID_FIELD, CLIENT_SECRET_FIELD } from 'module-runtime/secrets/oauth2';
import { namedWaitOrLeastMs } from 'module-runtime/vendor_wait';
import { z } from 'zod';

import type { AdapterModuleDefinition, AdapterModuleMethods, CredentialFields, ModuleContext, ModuleCreation, ModuleLog } from './define';
import { inProcessFiles, thrownFor } from './adapter_protocol';
import { HOST_PART, type HostPart } from './component/call';
import { componentImports, fetchAsModule, HOST_MODELS, importedNames, randomVersionRefusal, SUSPENDING_IMPORTS, type HttpShim, type InstanceCalls } from './component_imports';
import { CALL_SCOPE, CALL_SCOPE_VERSION, callScope, callScopeVersionRefusal } from './component_state_host';
import { memoryKv } from './embed';
import { ModuleAnswerInvalid, moduleContext, noCredential, refusingFiles } from './in_process';
import { addressFieldRefusal, addressIn, lentAddress, originOf, originShown, urlAsTheHostReadsIt, type Origin } from './lent_address';
import { currentCallOrigin, lendingFor, refusing, STATE_ID_FIELD, type CallOrigin, type Lending } from './state_lending';

/** What the embedder's models role answers one call with: the models door's request
 *  and answer. An answer may be the door's refusal past the budget the request
 *  carries (`{ error: { kind: 'budget', message }, cost }`); a failure is thrown. */
export type HostModels = (request: HostModelRequestShape, asking: { module: string }) => Promise<HostModelPricedAnswerShape>;

/** What the embedder lends the components it loads, each part only to a component whose package declares it. */
export interface ModuleHostLending {
  /** Lent to a component whose package declares `models`. Absent: such a component is refused at load. */
  models?: HostModels;
}

export interface ComponentLoading {
  /** The hosts the module's package declares (`lf.reaches`): reached over
   *  HTTPS on the default port only. A call may also reach the origin of its
   *  own `ctx.config.baseUrlOverride` and of its credential's address
   *  (`addressField`); no other call may. */
  reaches?: readonly string[];
  /** The credential field the module's package names as the one that holds
   *  its server's address (`lf.addressField`). Its origin is lent to the calls
   *  made with that credential only. */
  addressField?: string;
  /** Lend a credential's address on any scheme and port. Default false: only
   *  over https on port 443, since a credential's fields are a tenant's and
   *  one Node host serves many tenants; any other address is refused by name.
   *  Set only by the embedding program's own code, never from a credential, a
   *  tenant's setting or the module. */
  lendAnyAddress?: boolean;
  /** The package declares `lf.reachesAnyHost`: its requests may go to any host
   *  over HTTPS on the default port. Default false. */
  reachesAnyHost?: boolean;
  /** What the module's package says (lf.name, lf.capabilities). Absent: it declares no capabilities. */
  declared?: { package: string; capabilities: readonly string[] };
  /** The numbers a `jwtBearer` declaration is held to when the manifest is read (how many fields it may keep, how far `iat` is set back), as the embedding program's own host reads them. Default: `DEFAULT_TOKEN_SETTINGS`. */
  tokenSettings?: TokenSettings;
  /** Default 300000. */
  callDeadlineMs?: number;
  /** Where the instance's log lines go. Default: warnings and errors to the console. */
  log?: ModuleLog;
  /** What the embedder lends a component that declares it. */
  moduleHost?: ModuleHostLending;
}

/** One call of the component's `handle`. */
export interface ComponentRequest {
  /** Sent as JSON, with the call's host part added (`component/call.ts`). */
  envelope: Readonly<Record<string, unknown>>;
  /** What the call is, as a crash names it. Default `handle`. */
  method?: string;
  /** The address in the address field of the credential the envelope carries. */
  credentialAddress?: string;
  /** What a component that keeps state is lent. Absent: refusing('this call lends no module state'). */
  lending?: Lending;
}

/** Every credential field this host reads as its user's configuration: the
 *  app a credential refreshes as when the embedder names none
 *  (`secretsCredential`), and the module's address field (an origin its calls
 *  may reach). Only the user sets them, so a component's update to any is
 *  refused. listen-fire's host reads more (its install's overrides, its
 *  entries' owners); the embedder's own configuration is `ctx.config`, which
 *  no update reaches. */
const CONFIGURATION_FIELDS: readonly string[] = [CLIENT_ID_FIELD, CLIENT_SECRET_FIELD, STATE_ID_FIELD];

/** A component's one instance, called as a module whose context is `ctx`. */
export interface LoadedComponent {
  /** How errors and logs name the module: a file's name without `.wasm`, or the name a caller of `loadComponentBytes` gave. */
  readonly name: string;
  /** `handle(ctx.config.tenant, envelope)`, lent `ctx`'s fetch and base URL. */
  call(ctx: ModuleContext, request: ComponentRequest): Promise<string>;
  /** A URL the component handed its host (a file's), fetched through
   *  `ctx.fetch` as a call with `ctx` and that credential address could have
   *  fetched it, or refused by name. A redirect is answered as it is. */
  fetch(ctx: ModuleContext, handed: { url: string; credentialAddress?: string }): Promise<Response>;
  /** It imports the handle. */
  readonly keepsState: boolean;
  /** declared.package, when given. */
  readonly package: string | undefined;
  /** The credential field whose address a call is lent (`ComponentLoading.addressField`). */
  readonly addressField: string | undefined;
  /** `ComponentLoading.lendAnyAddress`. */
  readonly lendAnyAddress: boolean;
}

// ── Loading ─────────────────────────────────────────────────────────────────

function isObject(value: unknown): value is object {
  return (typeof value === 'object' || typeof value === 'function') && value !== null;
}

// A trap comes from Node's own realm, which a test runner's `instanceof Error` does not recognise.
function traceOf(trap: unknown): string {
  const stack: unknown = isObject(trap) ? Reflect.get(trap, 'stack') : undefined;
  return typeof stack === 'string' ? stack : String(trap);
}

function member(value: unknown, name: string, what: string): unknown {
  const found: unknown = isObject(value) ? Reflect.get(value, name) : undefined;
  if (found === undefined) throw new Error(`${what} has no ${name}`);
  return found;
}

function callable(value: unknown, name: string, what: string): (...args: unknown[]) => unknown {
  const fn = member(value, name, what);
  if (typeof fn !== 'function') throw new Error(`${what}'s ${name} is not a function`);
  return (...args) => Reflect.apply(fn, value, args);
}

function constructible(value: unknown, name: string, what: string): (...args: unknown[]) => unknown {
  const type = member(value, name, what);
  if (typeof type !== 'function') throw new Error(`${what}'s ${name} is not a class`);
  return (...args) => Reflect.construct(type, args);
}

/** A Node with JSPI, or a refusal naming the Node it needs. */
function requireJspi(): void {
  if (typeof Reflect.get(WebAssembly, 'Suspending') !== 'function' || typeof Reflect.get(WebAssembly, 'promising') !== 'function') {
    throw new Error(
      `a WebAssembly module needs WebAssembly JSPI, which this Node (${process.versions.node}) does not have: run it on Node 24.20 or later`,
    );
  }
}

/** Node's own `require` and `import()`: a test runner's module system (jest's)
 *  lends neither, and both are what the ES modules below load through. */
function nodeLoader(): { resolve(specifier: string): string; importEsm(specifier: string): Promise<unknown>; compileWasm(bytes: Uint8Array): unknown } {
  const what = "this Node's module loader";
  const nodeModule = callable(process, 'getBuiltinModule', 'process')('node:module');
  const nodeRequire = callable(nodeModule, 'createRequire', what)(__filename);
  if (typeof nodeRequire !== 'function') throw new Error(`${what} made no require`);
  const native: unknown = Reflect.apply(nodeRequire, undefined, ['./native_import.cjs']);
  const importEsm = callable(native, 'importEsm', 'native_import.cjs');
  const compileWasm = callable(native, 'compileWasm', 'native_import.cjs');
  const resolveFrom = callable(nodeRequire, 'resolve', what);
  return {
    resolve: (specifier) => {
      const found = resolveFrom(specifier);
      if (typeof found !== 'string') throw new Error(`${specifier} did not resolve`);
      return found;
    },
    importEsm: async (specifier) => importEsm(specifier),
    compileWasm: (bytes) => compileWasm(bytes),
  };
}

interface Tools {
  transpile(bytes: Uint8Array): Promise<{ files: ReadonlyMap<string, Uint8Array>; imports: readonly string[] }>;
  importEsm(specifier: string): Promise<unknown>;
  /** A core module, compiling: a promise of Node's own realm, which jco's
   *  JavaScript tells from a module by its class. */
  compileWasm(bytes: Uint8Array): unknown;
  shim: HttpShim;
}

let tools: Promise<Tools> | undefined;

/** module-kit's optional peers, as its package.json pins them: only a host
 *  that loads WebAssembly modules installs them (the transpiler is large). */
const TOOL_PACKAGES = ['@bytecodealliance/jco-transpile@0.25.0', '@bytecodealliance/preview3-shim@0.15.0'];

function isMissingModule(error: unknown): boolean {
  const code: unknown = isObject(error) ? Reflect.get(error, 'code') : undefined;
  return code === 'MODULE_NOT_FOUND' || code === 'ERR_MODULE_NOT_FOUND';
}

/** jco's transpiler and preview3-shim's HTTP resource types, loaded once. */
function loadTools(): Promise<Tools> {
  tools ??= (async (): Promise<Tools> => {
    const loader = nodeLoader();
    const load = (specifier: string) => {
      let found: string;
      try {
        found = loader.resolve(specifier);
      } catch (error) {
        if (!isMissingModule(error)) throw error;
        throw new Error(
          `loading a WebAssembly module needs ${specifier.split('/').slice(0, 2).join('/')}, which is not installed: ` +
            `install module-kit's optional peers beside it (npm install ${TOOL_PACKAGES.join(' ')})`,
        );
      }
      return loader.importEsm(pathToFileURL(found).href);
    };
    const [jco, fields, request, response, error, stream] = await Promise.all([
      load('@bytecodealliance/jco-transpile'),
      load('@bytecodealliance/preview3-shim/http/fields'),
      load('@bytecodealliance/preview3-shim/http/request'),
      load('@bytecodealliance/preview3-shim/http/response'),
      load('@bytecodealliance/preview3-shim/http/error'),
      load('@bytecodealliance/preview3-shim/stream'),
    ]);
    const transpileBytes = callable(jco, 'transpileBytes', 'jco');
    const HttpError = member(error, 'HttpError', 'preview3-shim');
    const newHttpError = constructible(error, 'HttpError', 'preview3-shim');
    const newStreamReader = constructible(stream, 'StreamReader', 'preview3-shim');
    const Response = member(response, 'Response', 'preview3-shim');
    const Request = member(request, 'Request', 'preview3-shim');
    const shim: HttpShim = {
      types: {
        Fields: member(fields, 'Fields', 'preview3-shim'),
        Request,
        RequestOptions: member(request, 'RequestOptions', 'preview3-shim'),
        Response,
      },
      httpError: (tag, message) => newHttpError(tag, message, message),
      httpErrorFrom: (failure) => callable(HttpError, 'from', 'HttpError')(failure),
      response: ({ status, headers, body }) => {
        const entries = callable(fields, '_fieldsFromEntriesChecked', 'preview3-shim')(headers);
        const contents = body === null ? null : newStreamReader(body);
        const made = callable(Response, 'new', 'Response')(entries, contents, Promise.resolve({ tag: 'ok', val: null }));
        const answer: unknown = Array.isArray(made) ? made[0] : undefined;
        callable(answer, 'setStatusCode', 'a response')(status);
        return answer;
      },
      schemeToString: callable(request, '_schemeToString', 'preview3-shim'),
      consumeBody: (sent) => {
        const consumed = callable(Request, 'consumeBody', 'Request')(sent, undefined);
        return Array.isArray(consumed) ? (consumed[0] ?? null) : null;
      },
    };
    return {
      shim,
      importEsm: loader.importEsm,
      compileWasm: loader.compileWasm,
      transpile: async (bytes) => {
        const result = await transpileBytes(bytes, {
          name: 'component',
          instantiation: 'async',
          asyncMode: 'jspi',
          asyncImports: SUSPENDING_IMPORTS,
          emitTypescriptDeclarations: false,
        });
        const files = new Map<string, Uint8Array>();
        for (const [name, content] of Object.entries(member(result, 'files', "jco's transpilation") ?? {})) {
          if (content instanceof Uint8Array) files.set(name, content);
        }
        const imports = member(result, 'imports', "jco's transpilation");
        if (!Array.isArray(imports) || !imports.every((name) => typeof name === 'string')) throw new Error("jco's transpilation lists no imports");
        return { files, imports };
      },
    };
  })();
  // A failed load is not kept: the next one tries again.
  tools.catch(() => (tools = undefined));
  return tools;
}

interface Transpiled {
  imports: readonly string[];
  /** The imports as the component writes them, with their versions. */
  importedNames: readonly string[];
  instantiate(imports: Record<string, Record<string, unknown>>): Promise<unknown>;
}

/** Where a component's bytes come from, and how messages name it. */
interface ComponentSource {
  key: string;
  name: string;
  shown: string;
  bytes: () => Promise<Uint8Array>;
  /** Bytes a caller handed over were never a file on disk, so jco's refusal is
   *  said as the module's, by the name the caller shows. */
  namesJcoRefusal: boolean;
}

const transpiled = new Map<string, Promise<Transpiled>>();

/** `make()` once per key; a failure is not kept, so the next asks again. */
function once<T>(cache: Map<string, Promise<T>>, key: string, make: () => Promise<T>): Promise<T> {
  const known = cache.get(key);
  if (known !== undefined) return known;
  const made = make();
  cache.set(key, made);
  made.catch(() => cache.delete(key));
  return made;
}

/** The component from `source` as jco's JavaScript, its core modules compiled once. */
function transpile(source: ComponentSource): Promise<Transpiled> {
  const { shown } = source;
  return once(transpiled, source.key, async () => {
    const bytes = await source.bytes();
    const { transpile: run, importEsm, compileWasm } = await loadTools();
    const { files, imports } = await (source.namesJcoRefusal
      ? run(bytes).catch((error: unknown) => {
          throw new Error(`the WebAssembly module ${shown} could not be read as a component: ${error instanceof Error ? error.message : String(error)}`);
        })
      : run(bytes));
    // After jco has accepted the bytes, so a file that is not a component is refused as jco refuses it.
    const names = (() => {
      try {
        return importedNames(bytes);
      } catch (error) {
        throw new Error(`the WebAssembly module ${shown} has imports this host cannot read: ${error instanceof Error ? error.message : String(error)}`);
      }
    })();
    const code = files.get('component.js');
    if (code === undefined) throw new Error(`jco wrote no JavaScript for ${shown}`);
    const generated = await importEsm(`data:text/javascript;base64,${Buffer.from(code).toString('base64')}`);
    const instantiate = callable(generated, 'instantiate', `jco's JavaScript for ${shown}`);
    const cores = new Map<string, unknown>();
    const coreModule = (name: unknown): unknown => {
      const core = typeof name === 'string' ? files.get(name) : undefined;
      if (typeof name !== 'string' || core === undefined) throw new Error(`jco asked for a core module ${String(name)} it did not write`);
      if (!cores.has(name)) cores.set(name, compileWasm(core));
      return cores.get(name);
    };
    return { imports, importedNames: names, instantiate: async (provided) => instantiate(coreModule, provided) };
  });
}

const components = new Map<string, Promise<LoadedComponent>>();

const lentIds = new WeakMap<object, number>();
let lentSeen = 0;

/** One number per object an instance is lent (a log, a models function), the same for the same object. */
function lentId(lent: object | undefined): number | null {
  if (lent === undefined) return null;
  const id = lentIds.get(lent) ?? ++lentSeen;
  lentIds.set(lent, id);
  return id;
}

/** Two loadings that differ in anything an instance is made with never share one. */
function loadingKey(source: ComponentSource, options: ComponentLoading): string {
  return JSON.stringify([
    source.key,
    [...(options.reaches ?? [])],
    options.addressField ?? null,
    options.lendAnyAddress === true,
    options.declared ?? null,
    options.reachesAnyHost === true,
    options.callDeadlineMs ?? null,
    options.tokenSettings ?? null,
    lentId(options.log),
    lentId(options.moduleHost?.models),
  ]);
}

/**
 * The component at `path`, its one instance made: refused by name when the
 * file is missing, when this Node has no JSPI, or when it imports what this
 * host does not lend. Loaded once per path and allowed hosts.
 */
export function loadComponent(path: string, options: ComponentLoading = {}): Promise<LoadedComponent> {
  return loadComponentFrom(pathSource(path), options);
}

function pathSource(path: string): ComponentSource {
  const file = resolve(path);
  return {
    key: file,
    name: basename(file, '.wasm'),
    shown: file,
    namesJcoRefusal: false,
    bytes: () =>
      readFile(file).catch((error: unknown) => {
        throw new Error(`the WebAssembly module ${file} could not be read: ${error instanceof Error ? error.message : String(error)}`);
      }),
  };
}

/** The most a timer waits: past it Node fires after 1 ms. */
const MAX_TIMER_MS = 2_147_483_647;

function loadComponentFrom(source: ComponentSource, options: ComponentLoading): Promise<LoadedComponent> {
  try {
    requireJspi();
    const { callDeadlineMs, addressField } = options;
    const refusedField = addressField === undefined ? undefined : addressFieldRefusal(addressField);
    if (refusedField !== undefined) throw new Error(refusedField);
    if (callDeadlineMs !== undefined && !(Number.isInteger(callDeadlineMs) && callDeadlineMs >= 1 && callDeadlineMs <= MAX_TIMER_MS)) {
      throw new Error(`callDeadlineMs must be a whole number of milliseconds from 1 to ${MAX_TIMER_MS}; this is ${String(callDeadlineMs)}`);
    }
  } catch (error) {
    return Promise.reject(error);
  }
  return once(components, loadingKey(source, options), () => instantiated(source, options));
}

/** What a module's package may say it takes (`lf.capabilities`), as listen-fire's `Capability::LENT`. */
const LENT_CAPABILITIES: readonly string[] = ['state', 'models'];

/** Why the package's capabilities and the component's imports cannot both be right, if they cannot. */
function capabilityRefusal(input: { module: string; declared: readonly string[]; imported: readonly string[] }): string | undefined {
  const { module, declared, imported } = input;
  const unlent = declared.find((capability) => !LENT_CAPABILITIES.includes(capability));
  if (unlent !== undefined) return `lf.capabilities names "${unlent}", which this module-kit does not lend (it lends: ${LENT_CAPABILITIES.join(', ')})`;
  if (LENT_CAPABILITIES.every((capability) => declared.includes(capability) === imported.includes(capability))) return undefined;
  return `module "${module}" declares capabilities [${declared.join(', ')}] in its package, but its component imports [${imported.join(', ')}]: rebuild it with the module kit, or correct lf.capabilities`;
}

const BOTH_EXPORTS = `the component imports ${CALL_SCOPE}@${CALL_SCOPE_VERSION} and also exports lf:module/adapter@0.1.0; a module that keeps state exports only lf:module/scoped-adapter@0.1.0`;

/**
 * The models door a component that declares `models` asks through: one request
 * read as the models door reads it, asked of the embedder's models for `module`,
 * and its answer read as the door answers. An ask whose budget is spent (zero or
 * less) is refused in listen-fire's words without asking, as listen-fire's door
 * refuses it; the door keeps no account of a run, so what the run may still
 * spend is the figure the ask carries.
 */
function modelsDoor(input: { module: string; models: HostModels }): (request: string) => Promise<string> {
  const { module, models } = input;
  return async (text) => {
    let json: unknown;
    try {
      json = JSON.parse(text);
    } catch {
      throw new Error('the model request is not JSON');
    }
    const request = HostModelRequest.safeParse(json);
    if (!request.success) throw new Error(`the model request is not a models door request: ${issueOf(request.error)}`);
    const remaining = request.data.budget?.remainingMicrodollars;
    if (typeof remaining === 'number' && remaining <= 0) return JSON.stringify({ error: { kind: 'budget', message: BUDGET_SPENT_MESSAGE }, cost: [] });
    const answer = HostModelPricedAnswer.safeParse(await models(request.data, { module }));
    if (!answer.success) throw new Error(`the embedder's models (moduleHost.models) answered outside the models door's shape: ${issueOf(answer.error)}`);
    return JSON.stringify(answer.data);
  };
}

/** One call on the instance: its answer, and the end of the handle it was lent, if it keeps state. */
interface Called {
  answer: Promise<unknown>;
  end(): void;
}

type Handle = (call: { tenant: string; envelope: string; lending: Lending; deadlineAt: number }) => Called;

type Outcome = { kind: 'answered'; answer: unknown } | { kind: 'timedOut' };

/** As listen-fire's host gives each call (`Loading::call_deadline`). */
const CALL_DEADLINE_MS = 300_000;

/** The envelope as the component is handed it: never a setting the host keeps the state id in. */
function withoutStateId(envelope: Readonly<Record<string, unknown>>): Readonly<Record<string, unknown>> {
  const { settings } = envelope;
  if (!isPlainObject(settings)) return envelope;
  const kept = Object.entries(settings).filter(([name]) => name.toLowerCase() !== STATE_ID_FIELD);
  return { ...envelope, settings: Object.fromEntries(kept) };
}

async function instantiated(source: ComponentSource, loading: ComponentLoading): Promise<LoadedComponent> {
  const { name, shown } = source;
  const { declared, log, callDeadlineMs = CALL_DEADLINE_MS } = loading;
  const reaches = [...(loading.reaches ?? [])];
  const reachesAnyHost = loading.reachesAnyHost === true;
  const component = await transpile(source);
  const calls: InstanceCalls = { running: new Map() };
  /** What a call with `ctx` and that credential address may reach besides the package's hosts, and why its address lends nothing, if it does not. */
  const lentTo = (ctx: ModuleContext, credentialAddress: string | undefined): { lent: Origin[]; unlent?: string } => {
    // The embedding program's own setting, never a tenant's: lent as given, on any scheme and port.
    const base = ctx.config.baseUrlOverride === undefined ? undefined : originOf(ctx.config.baseUrlOverride);
    const lent = base === undefined ? [] : [base];
    if (loading.addressField === undefined || credentialAddress === undefined || credentialAddress === '') return { lent };
    const address = lentAddress({ module: name, field: loading.addressField, address: credentialAddress, lendAnyAddress: loading.lendAnyAddress === true });
    return address.kind === 'lent' ? { lent: [...lent, address.origin] } : { lent, unlent: address.why };
  };
  const keepsState = component.imports.includes(CALL_SCOPE);
  const module = declared?.package ?? name;
  const capabilities = declared?.capabilities ?? [];
  // Before the imports are matched: a component that imports a capability its package does not declare is refused as that mismatch.
  const refused = capabilityRefusal({
    module,
    declared: capabilities,
    imported: [...(keepsState ? ['state'] : []), ...(component.imports.includes(HOST_MODELS) ? ['models'] : [])],
  });
  if (refused !== undefined) throw new Error(refused);
  const lentModels = loading.moduleHost?.models;
  if (capabilities.includes('models') && lentModels === undefined) throw new Error(`${module} declares models, and this host was given no models (moduleHost.models)`);
  const imports = componentImports({
    shim: (await loadTools()).shim,
    reaches,
    reachesAnyHost,
    calls,
    ...(log !== undefined ? { log } : {}),
    ...(capabilities.includes('models') && lentModels !== undefined ? { models: modelsDoor({ module, models: lentModels }) } : {}),
  });
  const missing = component.imports.filter((imported) => imported !== CALL_SCOPE && !Object.hasOwn(imports, imported));
  if (missing.length > 0) {
    throw new Error(`the WebAssembly module ${shown} imports ${missing.join(', ')}, which this host does not lend: build it against module-kit's world`);
  }
  const drifted = randomVersionRefusal(component.importedNames) ?? callScopeVersionRefusal(component.importedNames);
  if (drifted !== undefined) throw new Error(`the WebAssembly module ${shown} ${drifted}`);
  const fresh = async (): Promise<Handle> => {
    // Each instance its own scope: the handles it lends are its own calls'.
    const scope = callScope(log !== undefined ? { log } : {});
    const instance = await component.instantiate({ ...imports, [CALL_SCOPE]: scope.imports }).catch((error: unknown) => {
      throw new Error(`the WebAssembly module ${shown} could not be instantiated: ${error instanceof Error ? error.message : String(error)}`);
    });
    const what = `the WebAssembly module ${shown}`;
    if (!keepsState) {
      const handle = callable(member(instance, 'adapter', what), 'handle', `${what}'s adapter`);
      return ({ tenant, envelope }) => ({ answer: (async () => handle(tenant, envelope))(), end: () => {} });
    }
    if (isObject(instance) && Reflect.get(instance, 'adapter') !== undefined) throw new Error(BOTH_EXPORTS);
    const handle = callable(member(instance, 'scopedAdapter', what), 'handle', `${what}'s scopedAdapter`);
    return ({ tenant, envelope, lending, deadlineAt }) => {
      const opened = scope.open(lending, deadlineAt);
      return { answer: (async () => handle(opened.handle, tenant, envelope))(), end: () => opened.close() };
    };
  };
  let current: Promise<Handle> | undefined;
  const live = (): Promise<Handle> => {
    const made = (current ??= fresh());
    made.catch(() => {
      if (current === made) current = undefined;
    });
    return made;
  };
  // Made as the component loads, so what it cannot be given is refused there.
  await live();
  return {
    name,
    keepsState,
    package: declared?.package,
    addressField: loading.addressField,
    lendAnyAddress: loading.lendAnyAddress === true,
    async call(ctx, request) {
      const instance = live();
      const handle = await instance;
      const method = request.method ?? 'handle';
      const id = randomUUID();
      const part: HostPart = { call: id, ...(ctx.config.baseUrlOverride !== undefined ? { baseUrlOverride: ctx.config.baseUrlOverride } : {}) };
      const envelope = JSON.stringify({ ...withoutStateId(request.envelope), [HOST_PART]: part });
      calls.running.set(id, { fetch: ctx.fetch, log: ctx.log, ...lentTo(ctx, request.credentialAddress) });
      let called: Called | undefined;
      const crashed = (trap: unknown) => {
        // `handle` answers every module error as an envelope, so only a crash
        // rejects, and the instance it crashed goes with it.
        if (current === instance) current = undefined;
        ctx.log.error(`module "${name}" crashed during "${method}": ${traceOf(trap)}`);
      };
      // A module that never yields still holds Node's main thread past its
      // limit, as an in-process TypeScript adapter's loop would (listen-fire's
      // host interrupts it); one that waits is let go at its limit. Either way
      // its handle refuses from the limit on, and an answer after it is the limit's.
      let timer: NodeJS.Timeout | undefined;
      const deadlineAt = Date.now() + callDeadlineMs;
      const limit = new Promise<Outcome>((done) => {
        timer = setTimeout(() => done({ kind: 'timedOut' }), callDeadlineMs);
      });
      let outcome: Outcome;
      try {
        const started = handle({ tenant: ctx.config.tenant, envelope, lending: request.lending ?? refusing('this call lends no module state'), deadlineAt });
        called = started;
        outcome = await Promise.race([started.answer.then((answer): Outcome => ({ kind: 'answered', answer })), limit]);
        // The answer of a module that never waited settles before the timer's turn: it came after the limit all the same.
        if (outcome.kind === 'answered' && Date.now() >= deadlineAt) outcome = { kind: 'timedOut' };
      } catch (trap) {
        crashed(trap);
        throw new Error(`module "${name}" crashed during "${method}" (its log has the trace); it starts afresh on the next call`);
      } finally {
        clearTimeout(timer);
        called?.end();
        calls.running.delete(id);
      }
      switch (outcome.kind) {
        case 'answered':
          if (typeof outcome.answer !== 'string') throw new Error(`module "${name}" answered "${method}" with no text`);
          return outcome.answer;
        case 'timedOut':
          // Let go, as listen-fire's host lets a call go: the instance carries on unless the call later crashes it.
          called?.answer.catch(crashed);
          throw new Error(`module "${name}" did not answer "${method}" within ${callDeadlineMs / 1000}s`);
        default:
          return outcome satisfies never;
      }
    },
    async fetch(ctx, { url, credentialAddress }) {
      try {
        urlAsTheHostReadsIt(url);
      } catch {
        throw new Error(`module "${name}" handed its host a URL that does not parse`);
      }
      const { lent, unlent } = lentTo(ctx, credentialAddress);
      const fetched = await fetchAsModule({ url, fetch: ctx.fetch, hosts: { declared: reaches, anyHost: reachesAnyHost, origins: lent } });
      switch (fetched.kind) {
        case 'answered':
          return fetched.response;
        // The words the component's own fetch says for the same refusal.
        case 'denied': {
          // The same line a request of the module's own gets, so one refusal reads alike either way.
          const why = fetched.why ?? unlent;
          if (why !== undefined) ctx.log.warn(`listen-fire refused this module's request to ${fetched.what}: ${why}`);
          throw new Error(`module "${name}" handed its host a URL this module may not reach (${fetched.what}): ${fetched.why ?? 'the host refused the request'}`);
        }
        case 'followed':
          throw new Error(`module "${name}": ${fetched.message}`);
        default:
          return fetched satisfies never;
      }
    },
  };
}

// ── As an adapter module ────────────────────────────────────────────────────

const modules = new Map<string, Promise<AdapterModuleDefinition>>();

/** A context for the manifest read as the module loads: no tenant, nothing lent. */
function loadingContext(): ModuleContext {
  return moduleContext({
    tenant: '',
    credential: noCredential('the manifest is read with no credential'),
    log: { debug: () => {}, info: () => {}, warn: (message) => console.warn(message), error: (message) => console.error(message) },
    files: refusingFiles('the manifest is read with no files'),
    kv: memoryKv(),
    validateResults: false,
  });
}

/** The component's own manifest, checked as a served module's is. */
async function readManifest(component: LoadedComponent, loading: ComponentLoading): Promise<WireManifestResultShape> {
  const envelope = { protocolVersion: PROTOCOL_VERSION, method: 'manifest', cacheScopeId: '<manifest>', params: {} };
  const body = answerOf(component.name, 'manifest', await component.call(loadingContext(), { envelope, method: 'manifest', lending: refusing('module state is not lent to a "manifest" call') }));
  if (!body.ok) throw new Error(`module "${component.name}" refused its manifest: ${body.error.code} — ${body.error.message}`);
  const standing = protocolStanding(body.result, { host: { name: '@listen-fire/module-kit', version: LANGUAGE_VERSION } });
  if (!standing.ok) throw new Error(`module "${component.name}" refused: ${standing.message}`);
  const manifest = METHODS.manifest.result.safeParse(body.result);
  if (!manifest.success) throw new ModuleAnswerInvalid(component.name, 'manifest', issueOf(manifest.error));
  if (manifest.data.plugins !== undefined) throw new Error(`module "${component.name}" offers functions (a plugin module), and this loader loads adapters only: run it in listen-fire, which runs a plugin module's component`);
  // As listen-fire reads a WebAssembly module's: a jwtBearer token address among the hosts its package lists.
  const hosts = loading.reaches === undefined ? undefined : { hosts: loading.reaches, anyHost: loading.reachesAnyHost === true };
  refuseDeclarations(
    {
      module: component.name,
      package: component.package ?? component.name,
      reaching: { kind: 'component', hosts },
      methods: manifest.data.methods,
      settings: (manifest.data.settings ?? []).map((setting) => setting.name),
      positionArgs: (manifest.data.positionArgs ?? []).map((arg) => arg.name),
    },
    manifest.data.credentials ?? [],
    loading.tokenSettings,
  );
  // As listen-fire refuses the pair: the host makes the token from the credential's key, and would send it to an address a user typed.
  if (loading.addressField !== undefined && (manifest.data.credentials ?? []).some((declaration) => declaration.kind === 'jwtBearer')) {
    throw new Error(
      `${DECLARATION_REFUSED}: module "${component.name}": credentials.kind: ${component.package ?? component.name} may reach the address its user types in its credential field "${loading.addressField}", so it cannot declare a jwtBearer credential, whose token it would be sent`,
    );
  }
  return manifest.data;
}

function issueOf(error: z.ZodError): string {
  const issue = error.issues[0];
  return issue ? `${issue.path.join('.') || '(result)'}: ${issue.message}` : 'invalid';
}

/** An answer off `handle`, as the protocol's response envelope. */
function answerOf(module: string, method: string, answer: string) {
  let json: unknown;
  try {
    json = JSON.parse(answer);
  } catch {
    throw new Error(`module "${module}" answered "${method}" with something that is not JSON`);
  }
  const body = RpcResponse.safeParse(json);
  if (!body.success) throw new ModuleAnswerInvalid(module, method, `the response envelope: ${issueOf(body.error)}`);
  return body.data;
}

/** The manifest as the host's catalog reads it. */
function adapterManifestOf(module: string, wire: WireManifestResultShape): AdapterManifest {
  const triggers = z.array(triggerTypeSchema).safeParse(wire.supportedTriggers);
  if (!triggers.success) throw new ModuleAnswerInvalid(module, 'manifest', `supportedTriggers: ${issueOf(triggers.error)}`);
  return {
    adapterType: wire.adapterType,
    // The wire carries no display name: a component is shown by its type, as
    // a served module is.
    displayName: wire.adapterType,
    supportedTriggers: triggers.data,
    methods: wire.methods,
    ...(wire.credentials !== undefined && wire.credentials.length > 0 ? { declaredCredentials: wire.credentials.map((declared) => declared.name) } : {}),
    ...(wire.description !== undefined ? { description: wire.description } : {}),
    ...(wire.listenSettingsBecome !== undefined ? { listenSettingsBecome: wire.listenSettingsBecome } : {}),
    ...(wire.listensLimitedBefore !== undefined ? { listensLimitedBefore: wire.listensLimitedBefore } : {}),
    ...(wire.replaces !== undefined ? { replaces: wire.replaces } : {}),
    ...(wire.retiredSettings !== undefined ? { retiredSettings: wire.retiredSettings } : {}),
    ...(wire.positionArgs !== undefined ? { positionArgs: wire.positionArgs } : {}),
    ...(wire.introspectedSchema !== undefined ? { introspectedSchema: wire.introspectedSchema } : {}),
    ...(wire.resendWindowSeconds !== undefined ? { resendWindowSeconds: wire.resendWindowSeconds } : {}),
  };
}

/** The definition both loaders build from a loaded component and its manifest. */
function adapterDefinition(component: LoadedComponent, manifest: WireManifestResultShape): AdapterModuleDefinition {
  return {
    kind: 'adapter',
    name: component.name,
    manifest: adapterManifestOf(component.name, manifest),
    credentials: manifest.credentials ?? [],
    ...(manifest.limits !== undefined ? { limits: manifest.limits } : {}),
    ...(manifest.hostLimits === true ? { hostLimits: true } : {}),
    ...(manifest.settings !== undefined ? { settings: manifest.settings } : {}),
    ...(manifest.inbound !== undefined ? { inbound: manifest.inbound } : {}),
    ...(manifest.poll !== undefined ? { poll: manifest.poll } : {}),
    ...(manifest.periodic !== undefined ? { periodic: manifest.periodic } : {}),
    ...(manifest.protocolMinor !== undefined ? { protocolMinor: manifest.protocolMinor } : {}),
    ...(component.keepsState && component.package !== undefined ? { statePackage: component.package } : {}),
    ...(component.addressField !== undefined ? { addressField: component.addressField, lendAnyAddress: component.lendAnyAddress } : {}),
    create: (ctx, creation) => componentAdapter({ component, manifest, ctx, creation }),
  };
}

function loadModuleFrom(source: ComponentSource, options: ComponentLoading): Promise<AdapterModuleDefinition> {
  try {
    requireJspi();
  } catch (error) {
    return Promise.reject(error);
  }
  return once(modules, loadingKey(source, options), async () => {
    const component = await loadComponentFrom(source, options);
    return adapterDefinition(component, await readManifest(component, options));
  });
}

/**
 * The module built as the WebAssembly component at `path`, as an adapter
 * module definition any host loads in process (`createEmbeddedHost`'s
 * `modules`). Its manifest is read once, as it loads.
 */
export function loadComponentModule(path: string, options: ComponentLoading = {}): Promise<AdapterModuleDefinition> {
  return loadModuleFrom(pathSource(path), options);
}

export interface ComponentFromBytes extends ComponentLoading {
  /** The definition's `name`. */
  name: string;
  /** How messages name the component: where the bytes came from. */
  shown: string;
}

/**
 * The module built from the component's `bytes`, as `loadComponentModule`
 * builds one from a file. The caller checked these bytes (against a lock
 * file); loading them directly means the bytes that were checked are the
 * bytes that run. Loaded once per SHA-256 of the bytes, name and allowed hosts.
 */
export function loadComponentBytes(bytes: Uint8Array, options: ComponentFromBytes): Promise<AdapterModuleDefinition> {
  // The caller may refill its array once this returns, and the load reads the bytes later.
  const held = new Uint8Array(bytes);
  const digest = createHash('sha256').update(held).digest('hex');
  return loadModuleFrom(
    { key: JSON.stringify(['sha256', digest, options.name]), name: options.name, shown: options.shown, namesJcoRefusal: true, bytes: async () => held },
    options,
  );
}

/**
 * A call's params as a module's wire carries them: every file this side
 * names by its owning instance (with its credential and construction args)
 * or by its store key, wherever it lies, named by its owner type and handle
 * instead. The served-module client respells a file at each slot one rides (a
 * write's fields, a position's resources); every envelope this host sends
 * passes through here, so no method carries this side's spelling across.
 * This only respells: whether a value is a file stays the envelope's to say.
 */
function wireFiles(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(wireFiles);
  const ref = isFileValue(value) ? { ...value } : fileDescriptorOf(value);
  const source = ref?.source;
  if (ref !== undefined && source !== undefined && !('ownerAdapterType' in source)) return wireFileRef(ref);
  if (ref !== undefined || !isPlainObject(value)) return value;
  return Object.fromEntries(Object.entries(value).map(([key, member]) => [key, wireFiles(member)]));
}

/** Optional members a host tests for (`if (adapter.edgesFrom)`): absent unless the manifest lists them. */
const OPTIONAL_MEMBERS = [
  'edgesFrom',
  'preprocessInbound',
  'listEventTypes',
  'readRecord',
  'describeOpaqueId',
  'translateFilter',
  'getDedupRules',
  'resolveFileRef',
  'invokeFieldFunction',
  'linkRecords',
  'unlinkRecords',
  'ensureEventSubscription',
  'removeEventSubscription',
  'refreshEventSubscription',
  'checkInbound',
  'poll',
  'runPeriodic',
  'refreshCredential',
] as const satisfies readonly MethodName[];

async function* chunksOf(body: ReadableStream<Uint8Array>): AsyncGenerator<Uint8Array> {
  const reader = body.getReader();
  for (;;) {
    const { done, value } = await reader.read();
    if (done) return;
    yield value;
  }
}

type Wire<M extends MethodName> = z.output<(typeof METHODS)[M]['result']>;
type Returned<K extends keyof AdapterModuleMethods> = AdapterModuleMethods[K] extends ((...args: never[]) => infer R) | undefined ? Awaited<R> : never;
type AwaitedKeys = Awaited<ReturnType<NonNullable<AdapterModuleMethods['arrivals']>['awaitKeys']>>;

/**
 * What each method answers once the protocol's schema has checked it: the
 * member's own result where the member hands it on as it is, and the wire's
 * shape where the member turns it into the in-process one.
 */
type Answer<M extends MethodName> = M extends 'getFieldValue' | 'resolveFileRef'
  ? Wire<M>
  : M extends 'updateRecord'
    ? UpdateResult | (ExternalRecordRef & { association?: ParentAssociation })
    : M extends 'ensureEventSubscription' | 'refreshEventSubscription'
      ? Returned<M> | null
      : M extends 'iterateRelated' | 'iterateRelatedPage'
        ? Returned<'iterateRelatedPage'>
        : M extends 'awaitKeys'
          ? AwaitedKeys
          : M extends keyof AdapterModuleMethods
            ? Returned<M>
            : Wire<M>;

/** The credential a component is sent: never the field its host keeps the state id in, however it is cased. */
function withoutStateIdField(fields: CredentialFields): CredentialFields {
  return Object.fromEntries(Object.entries(fields).filter(([name]) => name.toLowerCase() !== STATE_ID_FIELD));
}

/** The names in a module's update to its credential that its host reads as its user's configuration, which only its user sets. */
export function refusedUpdateFields(fields: CredentialFields, addressField?: string): string[] {
  const address = addressField?.toLowerCase();
  return Object.keys(fields).filter((name) => CONFIGURATION_FIELDS.includes(name) || name.toLowerCase() === STATE_ID_FIELD || name.toLowerCase() === address);
}

/** The state id a credential holds: only the exact field name, as `state_id_of` in `crates/lf/src/secrets.rs` reads it, and only a non-empty text. */
function stateIdOf(fields: CredentialFields | undefined): string | undefined {
  const id: unknown = fields?.[STATE_ID_FIELD];
  return typeof id === 'string' && id !== '' ? id : undefined;
}

/** Whether a credential update answered by a call is written: not when the call
 *  was sent one state id and the credential now has another, since the
 *  credential was signed in again while the call ran. */
export function updateLands(ids: { sent: string | undefined; stored: string | undefined }): boolean {
  const { sent, stored } = ids;
  return sent === undefined || sent === '' || stored === undefined || stored === '' || sent === stored;
}

/** The adapter `create(ctx)` answers: each method one envelope to `handle`. */
function componentAdapter(input: {
  component: LoadedComponent;
  manifest: WireManifestResultShape;
  ctx: ModuleContext;
  creation: ModuleCreation | undefined;
}): AdapterModuleMethods {
  const { component, manifest, ctx, creation } = input;
  const module = component.name;
  // This adapter instance is the run scope the module caches by.
  const cacheScopeId = randomUUID();
  const advertised = new Set(manifest.methods);
  // When the provider's asked-for quiet ends: every call of this connection
  // waits it out, as the host's limiter holds a served module's callers.
  let quietUntil = 0;
  // Once per adapter: the store the embedder gave, already wrapped with the
  // limits, and the module's name from the package the embedder declared.
  const place =
    creation?.moduleState === undefined || component.package === undefined
      ? undefined
      : { store: creation.moduleState, tenant: ctx.config.tenant, module: component.package };

  const addressOf = (fields: CredentialFields | undefined): string | undefined =>
    fields === undefined || component.addressField === undefined ? undefined : addressIn(fields, component.addressField);

  /** A module's update to its credential, refused when it carries a field
   *  this host reads as its user's configuration. */
  const ownFields = <F extends Record<string, string>>(fields: F): F => {
    const declared = manifest.credentials?.find((credential) => credential.name === ctx.credential.name);
    if (declared !== undefined) refuseTokenUpdate(module, declared, fields);
    const carried = refusedUpdateFields(fields, component.addressField);
    if (carried.length > 0) {
      throw new Error(
        `module "${module}" answered an update to its credential's ${carried.join(', ')}: a WebAssembly module may not change what its host reads as its user's configuration, which only its user sets`,
      );
    }
    return fields;
  };

  const send = async (method: MethodName, params: unknown, origin: CallOrigin | undefined) => {
    const quiet = quietUntil - Date.now();
    if (quiet > 0) await new Promise((done) => setTimeout(done, quiet));
    const stored = ctx.credential.name === '' ? undefined : await ctx.credential.fields();
    const stateId = stateIdOf(stored);
    // Never a jwtBearer key, by its declaration or by its name stored on the credential, nor a host's token field.
    const credential = stored === undefined ? undefined : { name: ctx.credential.name, fields: sentFields(module, manifest.credentials ?? [], withoutStateIdField(stored)) };
    const settings = ctx.config.constructionArgs;
    refuseKeyInSettings(module, manifest.credentials ?? [], settings);
    const envelope = {
      protocolVersion: PROTOCOL_VERSION,
      method,
      cacheScopeId,
      params: wireFiles(params),
      ...(credential !== undefined ? { credential } : {}),
      ...(Object.keys(settings).length > 0 ? { settings } : {}),
      ...(ctx.config.inboundUrl !== undefined ? { inbound: { url: ctx.config.inboundUrl } } : {}),
    };
    const address = addressOf(credential?.fields);
    const lending = component.keepsState
      ? lendingFor({ method, origin, credential: credential === undefined ? undefined : { name: credential.name, stateId }, place })
      : undefined;
    const body = answerOf(
      module,
      method,
      await component.call(ctx, {
        envelope,
        method,
        ...(address !== undefined ? { credentialAddress: address } : {}),
        ...(lending !== undefined ? { lending } : {}),
      }),
    );
    // Stored on a failure too: a rotated refresh token must not be lost.
    if (body.credentialUpdate !== undefined) {
      if (body.credentialUpdate.name !== ctx.credential.name) throw new Error(`module "${module}" answered an update for credential "${body.credentialUpdate.name}", which it was not sent`);
      const fields = ownFields(body.credentialUpdate.fields);
      // Only a call that was lent a state id can answer for a credential whose state has since changed.
      // A read that fails counts as nothing stored: the update may be a rotated token.
      const now = stateId === undefined ? undefined : stateIdOf(await ctx.credential.fields().catch(() => undefined));
      if (updateLands({ sent: stateId, stored: now })) await ctx.credential.update(fields);
      else ctx.log.warn(`credential "${ctx.credential.name}" was signed in again while a call made with the earlier sign-in ran, so the credential update that call answered is not written`);
    }
    for (const line of body.cost ?? []) ctx.spend.charge(line);
    const asked = namedWaitOrLeastMs({ seconds: body.retryAfter }, { where: `module "${module}": retryAfter` });
    if (asked !== undefined) quietUntil = Math.max(quietUntil, Date.now() + asked);
    return body;
  };

  /**
   * One method's answer: its result checked by the protocol's schema for the
   * method, or what the module threw. Sole sanctioned boundary `as`, the
   * served-module client's (`RemoteAdapter.call`): the wire schemas mirror the
   * in-process types structurally and more loosely, so a checked answer
   * re-enters the type its method declares (`Answer`).
   */
  const ask = async <M extends MethodName>(method: M, params: unknown): Promise<Answer<M>> => {
    // Read here, in the embedder's async context, before the call enters the
    // component: once it has waited, the component's runtime resumes calls from
    // one shared loop that no context follows (`component_imports.ts`). The
    // retry is made from the same place as the first try.
    const origin = currentCallOrigin();
    let body = await send(method, params, origin);
    // The provider refused the token: refreshed once, as the host refreshes a
    // served module's, when this host can.
    if (!body.ok && (body.error.code === 'unauthorized' || body.error.code === CREDENTIAL_REFUSED_CODE) && ctx.credential.refresh !== undefined) {
      await ctx.credential.refresh();
      body = await send(method, params, origin);
    }
    if (!body.ok) throw thrownFor(body.error);
    const result = METHODS[method].result.safeParse(body.result ?? null);
    if (!result.success) throw new ModuleAnswerInvalid(module, method, issueOf(result.error));
    return result.data as Answer<M>;
  };

  const pageMethod = advertised.has('iterateRelatedPage') ? 'iterateRelatedPage' : 'iterateRelated';
  const page = (related: object, cursor?: unknown) => ask(pageMethod, { ...related, ...(cursor !== undefined ? { cursor } : {}) });

  const adapter: AdapterModuleMethods = {
    adapterType: manifest.adapterType,
    supportedTriggers: adapterManifestOf(module, manifest).supportedTriggers,
    ...(manifest.webhookEventTypeId !== undefined ? { webhookEventTypeId: manifest.webhookEventTypeId } : {}),
    // Whether its graph has containers cannot be seen from here: assumed, as
    // for a served module, since a wrong refusal costs a hop and a wrong
    // describe costs a call per entry.
    walksContainers: true,
    runtimeCapabilities: () => manifest.runtimeCapabilities,
    ...(advertised.has('awaitKeys') ? { arrivals: { awaitKeys: (keys) => ask('awaitKeys', keys) } } : {}),
    listEntryPoints: () => ask('listEntryPoints', {}),
    describe: (typeId) => ask('describe', { typeId }),
    edgesFrom: (position, cursor) => ask('edgesFrom', { position, ...(cursor !== undefined ? { cursor } : {}) }),
    resolveEntity: (query) => ask('resolveEntity', query),
    getFieldValue: async (field) => inProcessFiles(await ask('getFieldValue', field)),
    getRelated: (related) => ask('getRelated', related),
    ...(advertised.has('iterateRelated') || advertised.has('iterateRelatedPage')
      ? {
          iterateRelatedPage: (related, cursor) => page(related, cursor),
          iterateRelated: async function* (related) {
            for (let cursor: unknown = undefined, first = true; first || cursor !== undefined; first = false) {
              const { items, nextCursor, more } = await page(related, cursor);
              yield* items;
              // A stream has no member to say it was cut, and a walk read to its end must not look whole.
              if (more) throw new Error(`module "${module}": its last page of ${pageMethod} says the module stopped at its own ceiling with records it did not answer, so the walk was cut`);
              cursor = nextCursor ?? undefined;
            }
          },
        }
      : {}),
    createRecord: (write) => ask('createRecord', write),
    updateRecord: async (update) => {
      const updated = await ask('updateRecord', update);
      if ('notFound' in updated) return updated;
      // Silence about the parent it was handed is no link: a write that named
      // one fails rather than report an attach the module never claimed.
      return { ...updated, association: updated.association ?? unsupportedAssociation(update) };
    },
    deleteRecord: (deletion) => ask('deleteRecord', deletion),
    preprocessInbound: (inbound) => ask('preprocessInbound', inbound),
    checkInbound: (inbound) => ask('checkInbound', inbound),
    listEventTypes: () => ask('listEventTypes', {}),
    readRecord: (read) => ask('readRecord', read),
    describeOpaqueId: (opaque) => ask('describeOpaqueId', opaque),
    translateFilter: (filter) => ask('translateFilter', filter),
    getDedupRules: (rules) => ask('getDedupRules', rules),
    invokeFieldFunction: (invocation) => ask('invokeFieldFunction', invocation),
    linkRecords: (link) => ask('linkRecords', link),
    unlinkRecords: (unlink) => ask('unlinkRecords', unlink),
    ensureEventSubscription: async (subscription) => (await ask('ensureEventSubscription', subscription)) ?? undefined,
    removeEventSubscription: async (subscription) => {
      await ask('removeEventSubscription', subscription);
    },
    refreshEventSubscription: async (subscription) => (await ask('refreshEventSubscription', subscription)) ?? undefined,
    // The wire answers a URL (bytes never ride an envelope); in process a file is its stream.
    resolveFileRef: async (file) => {
      const { url, contentType } = await ask('resolveFileRef', { ref: file.ref });
      // The address of the credential as it is now, as listen-fire's host reads its owner's for a file.
      const address = ctx.credential.name === '' ? undefined : addressOf(await ctx.credential.fields());
      const response = await component.fetch(ctx, { url, ...(address !== undefined ? { credentialAddress: address } : {}) });
      if (!response.ok || response.body === null) {
        // A redirect, or a refusal: its body is never read, so nothing holds the connection.
        await response.body?.cancel();
        throw new Error(`module "${module}": its file at ${originShown(url)} could not be read (HTTP ${response.status})`);
      }
      const type = contentType ?? response.headers.get('content-type') ?? undefined;
      return { stream: Readable.from(chunksOf(response.body)), ...(type !== undefined ? { contentType: type } : {}) };
    },
    poll: (edge) => ask('poll', edge),
    runPeriodic: async (task) => {
      await ask('runPeriodic', task);
    },
    refreshCredential: async () => {
      const refreshed = await ask('refreshCredential', {});
      return { ...refreshed, fields: ownFields(refreshed.fields) };
    },
  };
  for (const name of OPTIONAL_MEMBERS) if (!advertised.has(name)) Reflect.deleteProperty(adapter, name);
  return adapter;
}
