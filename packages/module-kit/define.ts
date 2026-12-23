// A module: one integration, written once, loaded by every host. An adapter
// module is a system a movement reads and writes (`@lf/dealroom`); a plugin
// module is a set of functions a movement calls (`@lf/web`). Either one is its
// declarations (data the host acts on without knowing the module) and
// `create(ctx)`, which builds the methods over a context the HOST supplies:
// the credential, fetch, a logger, files, a key-value store and its config.
// Nothing in a module reaches the hosted product, a database or the recording
// layer; the host behind `ctx` is the only way out.
//
// The declarations are the adapter protocol's own (engine-contracts): what a
// module declares in process is exactly what its `manifest` answers over the
// wire, so the two transports cannot disagree about it.

import type {
  FileRef,
  WireCostLineShape,
  WireCredentialDeclarationShape,
  WireDeclaredLimitShape,
  WireInboundDeclarationShape,
  WireModuleSettingShape,
  WirePluginResultShape,
  WirePluginsDeclarationShape,
} from 'engine-contracts';
import type { ZodType } from 'zod';

import type { StreamingFetch } from './request_body';
import type { AdapterManifest, Arrival } from 'engine-contracts';
export type {
  EdgeSubscription,
  EnsureEdgeSubscriptionInput,
  RefreshEdgeSubscriptionInput,
  RemoveEdgeSubscriptionInput,
} from 'engine-contracts';
import type { Adapter } from 'module-runtime/adapter';
import type { BrowserSlot } from 'module-runtime/browser';
import type { ChatModelName } from 'engine-contracts';
import type { PluginDeclaration } from 'engine-contracts';

import type { FileLimits } from './file_limits';
import type { ModuleFileStore } from './file_store';
import type { ModuleStateCalls } from './module_state';

/** The credential field, and the setting name, the host keeps the state id in: a module never sees or chooses it. */
export const STATE_ID_FIELD = 'lf_state_id';

// ── The context a host hands a module ───────────────────────────────────────

/** A credential's fields: strings, by the names the declaration gives them. */
export type CredentialFields = Readonly<Record<string, string>>;

/** The install's credential, the first the module declares. */
export interface ModuleCredential {
  readonly name: string;
  /** Its fields now. Read per call, never kept: a refresh between calls is
   *  seen by the next one. */
  fields(): Promise<CredentialFields>;
  /** The provider changed it (a refreshed token, a rotated refresh token): the
   *  host merges these fields over the stored ones and writes them back. */
  update(fields: CredentialFields): Promise<void>;
  /** The provider refused the token: the host refreshes the credential with
   *  its own OAuth app (once, however many calls ask) and answers the new
   *  fields. Absent where the host refreshes before each call instead (a
   *  module served as a process: the calling host refreshes by expiry). */
  refresh?(): Promise<CredentialFields>;
}

export interface ModuleLog {
  debug(message: string, meta?: Record<string, unknown>): void;
  info(message: string, meta?: Record<string, unknown>): void;
  warn(message: string, meta?: Record<string, unknown>): void;
  error(message: string, meta?: Record<string, unknown>): void;
}

/** Files the host keeps for the module, whole in memory: bytes in, a file
 *  value out that a write or a record can carry, and the bytes of a file it
 *  was handed. What a module defined with `defineModule` has, from a host that
 *  lends them; a module defined with `defineFilesModule` gets `ModuleFileStreams` instead.
 *  @deprecated it leaves when the last module is converted to `defineFilesModule`. */
export interface ModuleFiles {
  put(input: { bytes: Uint8Array; name?: string; contentType?: string }): Promise<FileRef>;
  read(ref: FileRef): Promise<Uint8Array>;
  /** A short-lived URL a provider fetches the bytes from (an attachment the
   *  provider downloads itself). A file sent over the wire already carries
   *  one (`url`); this is for a file the host holds. */
  expose(ref: FileRef): Promise<{ url: string }>;
}

/** Bytes a module hands the host or reads from it, in chunks of any size. */
export type FileBytes = AsyncIterable<Uint8Array> | ReadableStream<Uint8Array> | Uint8Array;

/** What a stored file is called, and what the host is told of it. */
export interface PutFileInput {
  name: string;
  contentType: string;
  /** The length in bytes, when the module knows it before the last chunk. */
  size?: number;
}

/** Files a call moves through the host as streams (`lf.capabilities:
 *  ["files"]`, a module built as a component). The host lends them only to a
 *  call made inside a run, and refuses by its own text; the kit passes that
 *  text on unchanged, in a `FilesRefusedError`. */
export interface ModuleFileStreams {
  /** Stores `source` and answers the host's file value, unchanged. */
  put(source: FileBytes, input: PutFileInput): Promise<FileRef>;
  /** The file's bytes, in chunks. A file this call was given in its
   *  arguments, or one this call's `put` returned. Stopping early (a `break`,
   *  a `return`) releases the stream; a call may hold only eight open. When
   *  the file value carries a `size`, a stream that ends at another count (cut
   *  short, or running long) throws `FileCutShortError`; a file value with no
   *  size is not checked. */
  read(file: FileRef): AsyncIterable<Uint8Array>;
}

/** A module built as a component answers `resolveFileRef` with the bytes it
 *  has; the kit stores them through `ctx.files.put` and answers the stored
 *  file's value, so the module writes nothing more. */
export interface ResolvedFileSource {
  source: FileBytes;
  contentType?: string;
  /** The length in bytes, when the module knows it. */
  size?: number;
}

/** The files a host may lend: the platform's whole-bytes form, or a stream. */
export type LentFiles = ModuleFiles | ModuleFileStreams;

/** One model call. The host picks the provider for `model` (or its default),
 *  meters it and bills it to the run, exactly as for its own calls. */
export interface ModuleChat {
  /** Names the call in usage records and logs (`affinity.formatLocation`). */
  label: string;
  system: string;
  userMessage: string;
  model?: ChatModelName;
  effort?: 'low' | 'medium' | 'high';
}

/** The host's models, lent to a module whose writes ask one (a fuzzy name
 *  match, a free-text location made structured). */
export interface ModuleModels {
  /** The reply's text. */
  chat(input: ModuleChat): Promise<string>;
  /** The reply as `schema`, by forcing one tool call. */
  chatStructured<T>(input: ModuleChat & { schema: ZodType<T>; toolName: string; toolDescription: string }): Promise<T>;
}

/** One file the host's OCR slot reads: a scanned PDF's or an image's bytes. */
export interface ModuleOcrRead {
  bytes: Uint8Array;
  /** `application/pdf`, or an image type (`image/png`, `image/jpeg`, …). */
  contentType: string;
  name?: string;
  /** Names the read in cost lines and logs (`web.vc-url-retrieval`). */
  label: string;
}

/** The host's OCR slot: the text of a file with no text layer of its own.
 *  The read's cost is charged to the call that asked (`ctx.spend`). */
export interface ModuleOcr {
  /** Why the slot is empty, when the host knows it before a read; a read on
   *  an empty slot refuses saying so in any case. */
  readonly emptyBecause?: string;
  read(input: ModuleOcrRead): Promise<{ text: string; pages: number }>;
}

/** The host's facts about its own runs and waits, read at its records door
 *  (docs/contracts/system-events.md): `read('records.failedRuns', { … })`.
 *  The door names its methods and the rows each answers; check them. */
export interface ModuleRecords {
  read(method: string, params?: Record<string, unknown>): Promise<unknown>;
}

/** What the host keeps of a pure plugin's answers (adapter protocol 2.10):
 *  the module says when one changed, and the host asks it again. */
export interface ModulePluginAnswers {
  /** Forget `plugin`'s kept answer for `args` (as a call passes them, by
   *  position), or every answer of it without `args`. `plugin` is the name
   *  the module declares (`isMember`). */
  invalidatePluginAnswers(input: { plugin: string; args?: unknown[] }): Promise<void>;
}

/** Someone who linked their account on the provider to a user of the host
 *  (the platform's Telegram `/start` handshake): the provider's id for them,
 *  the host user's email as linked, and when. */
export interface LinkedIdentity {
  externalId: string;
  email: string;
  /** ISO-8601. */
  linkedAt?: string;
}

/** The host's record of who linked, for this install's tenant. The host
 *  writes it (a handshake is the host's own door); a module only reads it. */
export interface ModuleIdentities {
  /** Everyone linked, in the order they linked. */
  list(): Promise<LinkedIdentity[]>;
  /** One person by their provider id; null when they never linked. */
  find(externalId: string): Promise<LinkedIdentity | null>;
}

/** Small durable state of the module's own, per install (a dedup mark, a
 *  cursor nothing else holds, the items a user granted it). Values are JSON;
 *  `get` of a key never set answers undefined. A host may answer a key from
 *  its own records and refuse to `set` or `delete` it. */
export interface ModuleKv {
  get(key: string): Promise<unknown>;
  set(key: string, value: unknown): Promise<void>;
  delete(key: string): Promise<void>;
  /** Every entry whose key starts with `prefix`, in the order the keys were
   *  first set. */
  list(prefix: string): Promise<Array<{ key: string; value: unknown }>>;
  /** Write `value` only if the key still holds `expected` (undefined: the
   *  key is unset), compared as JSON values; answers whether it wrote. Of two
   *  writers that read the same value, one wins and the other learns it lost. */
  compareAndSet(key: string, expected: unknown, value: unknown): Promise<boolean>;
}

export interface ModuleConfig {
  /** The tenant the install belongs to. */
  readonly tenant: string;
  /** Where to reach the provider instead of its production URL: the dev
   *  loop's fakes. Absent in production. */
  readonly baseUrlOverride?: string;
  /** Non-credential construction arguments (an entry position such as a
   *  spreadsheet). */
  readonly constructionArgs: Readonly<Record<string, string>>;
  /** The host's name for the install's credential. A file the module owns
   *  names it in its source, so the host redeems the file on this same
   *  install. Absent where the host names it itself (the process transport's
   *  client rewrites every owned file). */
  readonly credentialRef?: string;
  /** Where the install's inbound requests reach this module (its door at
   *  the host, a module that checks its own inbound): what a link to the
   *  module points at. Absent where the host serves no door for it (no
   *  `publicUrl`, no listener). */
  readonly inboundUrl?: string;
}

/** Money a call spent on a paid service, charged to the run that made it
 *  (counted against its cost cap). */
export interface ModuleSpend {
  charge(line: WireCostLineShape): void;
}

export interface ModuleContext<Files extends LentFiles = ModuleFiles> {
  /** The one credential the connection names, under the declared alternative
   *  it fills (`credential.name`). Refuses when read if the request carried
   *  none. */
  credential: ModuleCredential;
  /** Default: the charge is dropped by a host that meters nothing. */
  spend: ModuleSpend;
  /** The standard fetch; for a module defined with `defineFilesModule` (built as a component) it also takes a source of bytes,
   *  or a function that opens one, as a body. */
  fetch: Files extends ModuleFileStreams ? StreamingFetch : typeof fetch;
  log: ModuleLog;
  files: Files;
  kv: ModuleKv;
  /** Refuses by name on a host that lends none. */
  models: ModuleModels;
  identities: ModuleIdentities;
  /** The host's browser slot: a real page to drive (a gated deck, a viewer
   *  that draws with script). Refuses by name, saying which slot is empty,
   *  on a host that has none. */
  browser: BrowserSlot;
  /** The host's OCR slot. Refuses by name, saying the slot is empty, on a
   *  host whose slot nothing fills. */
  ocr: ModuleOcr;
  /** The host's records door. Refuses by name on a host that serves none. */
  records: ModuleRecords;
  /** What the host asks of the module beyond a call: that a pure plugin's
   *  kept answers changed. A host that keeps none has none to forget. */
  host: ModulePluginAnswers;
  config: ModuleConfig;
}

// ── What a module's `create` returns ────────────────────────────────────────

/** A poll of one listenable edge (adapter protocol 2.6), made once for every
 *  listen on the same connection, edge, filter and scope. */
export interface PollEdgeInput {
  /** The edge, by its name in the schema (`Notes`). */
  edge: string;
  /** The part of the listens' WHERE on the edge you take (an Expression, as
   *  a hop's `where` hint is); absent when you take none of it. */
  filter?: unknown;
  /** The record the edge hangs off, by its id, when the listens watch it
   *  under one; absent for the whole connection. */
  scope?: string;
  /** What your previous poll answered as `cursor`; absent the first time.
   *  The host fires nothing on a first poll: it only keeps the cursor. */
  cursor?: unknown;
}

export interface PollEdgeAnswer {
  /** What arrived on the edge since `cursor`. Set `takenApplied: true` on
   *  an arrival only when you applied `filter` to it; without it the host
   *  checks the whole filter itself. */
  arrivals: Arrival[];
  /** What to hand you back next time. */
  cursor?: unknown;
  /** When the edge is next worth polling, as an ISO instant (adapter
   *  protocol 2.7): a host polls then when that is sooner than its interval,
   *  never sooner than a second on. Leave it out to be polled on the
   *  interval; an older host ignores it. */
  pollAgainAt?: string;
}

/** An adapter, plus the methods its declarations pair with. */
export type AdapterModuleMethods = Adapter & {
  /** Paired with the `poll` declaration: a poll of a listenable edge
   *  (adapter protocol 2.6), which answers its arrivals. */
  poll?(input: PollEdgeInput): Promise<PollEdgeAnswer>;
  /** Paired with the `periodic` declaration. */
  runPeriodic?(input: { name: string }): Promise<void>;
  /** For a provider whose refresh is not the standard OAuth 2 grant: the
   *  changed fields of `ctx.credential`. */
  refreshCredential?(): Promise<{ fields: CredentialFields }>;
};

/** The methods of a module that declares `"files"`: as an adapter's, except that
 *  `resolveFileRef` answers the bytes it has (`ResolvedFileSource`), not a Node
 *  stream. The kit stores them through `ctx.files.put`. */
export type FilesAdapterModuleMethods = Omit<AdapterModuleMethods, 'resolveFileRef'> & {
  resolveFileRef?(input: { ref: FileRef }): Promise<ResolvedFileSource>;
};

/** What either kind of adapter module's `create` returns. */
export type AnyAdapterModuleMethods = AdapterModuleMethods | FilesAdapterModuleMethods;

export interface PluginInvocation {
  /** The registered name (`fetch-url`) or the program's spelling (`fetch_url`). */
  name: string;
  /** The author's arguments, by name. */
  config: Record<string, unknown>;
  /** The fields extracted so far, inside a `through [ … ]` stage. */
  extractedContext: Record<string, unknown>;
}

export type PluginAnswer = WirePluginResultShape;

export interface PluginModuleMethods {
  invokePlugin(input: PluginInvocation): Promise<PluginAnswer>;
  refreshCredential?(): Promise<{ fields: CredentialFields }>;
}

// ── The definition ──────────────────────────────────────────────────────────

interface Common {
  /** The package (`@lf/dealroom`). */
  name: string;
  /** The credential it needs; the first is the one each call carries. */
  credentials: readonly WireCredentialDeclarationShape[];
  /** The provider's limits on calls, kept by the host's limiter. */
  limits?: readonly WireDeclaredLimitShape[];
  /** Declare only if every request to the provider goes through `ctx.fetch`:
   *  the host then stops counting calls, and `limits` count those requests.
   *  A request made any other way (the global `fetch`, another client) would
   *  go uncounted. Default: the host counts each call once. */
  hostLimits?: true;
  /** The minor of adapter protocol 2 it needs its host to speak, for a host
   *  behaviour it relies on. The manifest states it; absent, it states 0. The
   *  methods it offers never raise it (`protocolMinorOf`). */
  protocolMinor?: number;
}

/** What a host gives a module as it creates one, beside its context. A
 *  component never sees this: its loader builds the lending of each call from
 *  it. An in-process TypeScript definition that sets `statePackage` is handed
 *  it as it is, the whole store of every tenant held to the limits, and runs
 *  with the host's rights. */
export interface ModuleCreation {
  /** The embedder's store, wrapped by limitedModuleState. */
  moduleState?: ModuleStateCalls;
  /** Where the files a component moves are kept; a definition with `movesFiles` is refused without it. */
  fileStore?: ModuleFileStore;
  /** What of the file limits the host changes from `DEFAULT_FILE_LIMITS`. */
  fileLimits?: Partial<FileLimits>;
}

export interface AdapterModuleDefinition<Files extends LentFiles = ModuleFiles> extends Common {
  kind: 'adapter';
  /** What the host's catalog, editor and checker read about the adapter. */
  manifest: AdapterManifest;
  /** Construction arguments an install may give (`listen-fire connect`
   *  asks for them), read from `ctx.config.constructionArgs`. A module that
   *  declares none receives none. */
  settings?: readonly WireModuleSettingShape[];
  /** How its provider signs webhooks; the host verifies each delivery. */
  inbound?: WireInboundDeclarationShape;
  /** A polled source: the host calls `poll` this often per listen in the
   *  settings form. A listenable edge declares its own `pollEverySeconds`
   *  instead, and is polled with `{ edge, … }` (PollEdgeInput). */
  poll?: { intervalSeconds: number };
  /** Housekeeping the host runs per install. */
  periodic?: ReadonlyArray<{ name: string; intervalSeconds: number }>;
  /** The package whose module state its calls are lent: set by a loader of a
   *  component that keeps state, so a host can name the state it holds for it. */
  statePackage?: string;
  /** Set by a loader of a component that moves files (it declares `files`), so a host can refuse it before a call when it has no file store. */
  movesFiles?: true;
  /** The credential field whose address (scheme, host and port) the calls made
   *  with that credential are lent (its package's `lf.addressField`): set by a
   *  loader of a component, so a host can refuse an address it will not lend
   *  and show a person what will be reached. */
  addressField?: string;
  /** The address field's origin is lent on any scheme and port, not only over
   *  https on port 443: the embedding program's own choice, given to the loader. */
  lendAnyAddress?: boolean;
  create(ctx: ModuleContext<Files>, creation?: ModuleCreation): Files extends ModuleFileStreams ? FilesAdapterModuleMethods : AdapterModuleMethods;
}

export interface PluginModuleDefinition<Files extends LentFiles = ModuleFiles> extends Common {
  kind: 'plugin';
  /** Each plugin's declaration: its signature, and whether it may cost money. */
  plugins: readonly PluginDeclaration[];
  /** The plugins as a component's manifest declares them, each spec exactly as the component sent it (the form the checker reads). Set by a loader of a component, whose `plugins` is then empty; a definition written in TypeScript declares `plugins` instead. */
  declared?: WirePluginsDeclarationShape;
  /** The package the plugins are imported from, when `name` is not it: a loader of a component names the definition by the install, as it names an adapter's. Absent: `name`. */
  package?: string;
  /** As an adapter definition's: set by a loader of a component that keeps state, so a host can name the state it holds for it. */
  statePackage?: string;
  /** As an adapter definition's: set by a loader of a component that moves files, so a host can refuse it before a call when it has no file store. */
  movesFiles?: true;
  create(ctx: ModuleContext<Files>, creation?: ModuleCreation): PluginModuleMethods;
}

export type ModuleDefinition<Files extends LentFiles = ModuleFiles> = AdapterModuleDefinition<Files> | PluginModuleDefinition<Files>;

/** A definition whose context carries either form of files: what the kit's own
 *  loaders take, since each module's `create` names the form it is written
 *  for and a method's parameter is accepted either way. */
export type AnyModuleDefinition = ModuleDefinition<LentFiles>;

/** The adapter type a module answers to: the package name after its scope,
 *  `@lf/google-drive` → `google_drive`. */
export function moduleSlug(name: string): string {
  const bare = name.includes('/') ? name.slice(name.indexOf('/') + 1) : name;
  return bare.replace(/-/g, '_');
}

/** The package name after its scope, as it is spelled: `@lf/native-valuations`
 *  → `native-valuations`. */
function bareName(name: string): string {
  return name.includes('/') ? name.slice(name.indexOf('/') + 1) : name;
}

/**
 * A module, checked as it is defined: an adapter module's manifest names the
 * adapter its package does, and every declaration is well formed. The pairing
 * of declarations with methods is checked when the module is first loaded
 * (`moduleManifest`), since methods exist only once `create` has run.
 */
function checkedDefinition<D extends AnyModuleDefinition>(definition: D): D {
  // The bare name as spelled is accepted too: a built-in whose movement tag was
  // hyphenated before it was a module (`native-valuations`) keeps that tag,
  // which no slug can produce.
  if (definition.kind === 'adapter' && ![moduleSlug(definition.name), bareName(definition.name)].includes(definition.manifest.adapterType)) {
    throw new Error(
      `module ${definition.name}: its manifest names adapter "${definition.manifest.adapterType}", but the package answers to "${moduleSlug(definition.name)}"`,
    );
  }
  return definition;
}

export function defineModule<D extends ModuleDefinition>(definition: D): D {
  return checkedDefinition(definition);
}

/**
 * As `defineModule`, for a module that declares `"files"` in its
 * `lf.capabilities`: its `create` gets a context whose `files` is
 * `ModuleFileStreams`, which a module that does not declare it never has.
 */
export function defineFilesModule<D extends ModuleDefinition<ModuleFileStreams>>(definition: D): D {
  const checked = checkedDefinition(definition);
  fileStreamDefinitions.add(checked);
  return checked;
}

// A definition's type says which shape of files it was written against; a host needs to know it at run time.
const fileStreamDefinitions = new WeakSet<object>();

/** Whether `definition` was made by `defineFilesModule`: only such a module is lent `ModuleFileStreams`. */
export function declaresFileStreams(definition: AnyModuleDefinition): boolean {
  return fileStreamDefinitions.has(definition);
}
