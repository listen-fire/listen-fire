// The embedder's host in one piece. A tenant connects modules (each loaded in
// process over the tenant's own credential) and saves programs, checked
// against a catalog built from its connections and cached until they or its
// schema change. What a module says arrived is one delivery (`dispatch`): kept
// in one write, it runs every listen of the tenant's programs that it fires,
// once per arrival, and wakes the runs awaiting it; `tick` steps on the runs
// that parked on a timer once it is due. Every rule is the engine's own: the checker, the plan it answers for
// each listen, the judge of an arrival (`listenFires`), the check of what
// landed against the node a listen states it is (`landingMisfits`), the park sink, the
// waits and the drains. The embedder supplies its modules, a
// store, and what arrives; the engine's public parts this is built from serve a
// host that needs another shape (docs/embedding.md). Its own package, outside
// the core, because it loads modules through the module kit.

import { createHash, randomUUID } from 'node:crypto';

import { WireArrival, listenPlanSchema, memberPlans, tenantIdOf, type Arrival, type AwaitHead, type AwaitLanding, type ListenPlan, type ParkReason, type RunInput, type SegmentLimits } from 'engine-contracts';
import {
  STATE_ID_FIELD,
  adapterInProcess,
  checkFileLimits,
  inCallOrigin,
  inProcessValidationDefault,
  limitedModuleState,
  memoryKv,
  memoryModuleState,
  noCredential,
  noFileStoreRefusal,
  refusingFiles,
  secretsCredential,
  type AdapterModuleDefinition,
  type FileLimits,
  type InProcessAdapterModule,
  type LentFiles,
  type ModuleFileStore,
  type ModuleHost,
  type ModuleLog,
  type ModuleStateStore,
  type InProcessPluginModule,
  pluginsInProcess,
} from 'module-kit';
import { assertMaxReturnedDepthConfigured, refuseUnreadableReadsReturned } from 'movement-engine/public/boot-checks';
import { buildCatalogSnapshot, type CatalogAdapterInput } from 'movement-engine/public/catalog';
import { MovementEngineError, inProcessHost, introspectAdapter, pricedModels, type InProcessHostOptions } from 'movement-engine/public/embed';
import { NEVER_CANCELLED, type EngineHost } from 'movement-engine/public/host';
import { reportRunCost, reportRunCostLine } from 'movement-engine/public/models';
import {
  arrivalAsRead,
  arrivalReceiptKey,
  arrivalTriggerOf,
  landingMisfits,
  landingNode,
  landingTypesOf,
  listenConstructionsOf,
  listenFires,
  listenPlansOf,
  listenSchemaOf,
  plannedListensOf,
  readStamp,
  triggerAwaitsOf,
  type DeclaredNode,
  type LandingTypes,
  type PlannedListen,
} from 'movement-engine/public/inbound';
import type { Adapter } from 'movement-engine/public/adapter';

import { catalogPlugins, pluginInvoker, pluginTable, type PackagedPlugin, type PluginEntry } from './plugins';
import { MODELS_ROLE_EMPTY, type PackagedRole } from './roles';
import {
  ENGINE_VERSION,
  KeptChecks,
  MovementRunFailed,
  checkAnswerInRust,
  checkInputOf,
  parsePinned,
  resumeMovement,
  runMovement,
  settleRaceFrame,
  type CheckAnswer,
  type CheckCacheSlot,
  type MovementRunResult,
  type MovementWriteRecord,
} from 'movement-engine/public/movement-engine';
import {
  CANCELLED_BY_OPERATOR,
  DEFAULT_RESEND_WINDOW_MS,
  FIRE_EVENT_WORK_KIND,
  RESUME_TIMER_WORK_KIND,
  RUN_HOST_WORK_KINDS,
  RUN_LEASE_TTL_MS,
  SETTLE_RACE_WORK_KIND,
  WAKE_AWAIT_WORK_KIND,
  abandonRun,
  armTimerWake,
  clearIfQuiescent,
  drainDueTimers,
  heldMarks,
  drainOwedRaces,
  failRun,
  memoryRunHostStore,
  newArrivalsOf,
  nextTimerWake,
  parkSources,
  runHostWorkKindOf,
  runParkHost,
  sweepArrivals,
  waitWakeOf,
  wakeWait,
  withRunLease,
  type ArrivalRunStore,
  type ClaimedWork,
  type DeliveryRowStore,
  type DeliverySource,
  type DeliveryWait,
  type HeldRunLease,
  type NewWorkRow,
  type RunHost,
  type RunHostStore,
  type RunHostWorkKind,
  type RunRowStore,
  type RunSettle,
  type StepLeaf,
  type WaitWake,
} from 'movement-engine/public/run-host';
import {
  canonicalDeclaration,
  createMemoryVault,
  createSecretsFamily,
  fromKeyFile,
  pinFields,
  refuseDeclarations,
  sentFields,
  tokenPinOf,
  tokenSettingsOf,
  withTokenAddressOverride,
  approvedModuleName,
  refuseTokenFieldsGiven,
  type JwtBearerCredential,
  type SecretFields,
  type SecretsBackend,
  type TokenSettings,
} from 'movement-engine/public/secrets';

import { MANUAL, MANUAL_MANIFEST, invocationOf, manualAdapter } from './manual';
import { SYSTEM_ADAPTER_TYPE, SYSTEM_MANIFEST, systemAdapter } from './system';
import { shown } from './installed_lock';
import { addressIn, lentAddress } from 'module-kit/lent_address';
import { useEngineBuild, type EngineBuild } from '@listen-fire/movement-lang';

type CatalogSnapshot = RunInput['catalog'];

/** What a module reports arrived on a listenable edge (adapter protocol 2.6). */
export type { Arrival } from 'engine-contracts';

/** The unit `system`, and what a host that keeps the facts feeds it with: `systemEvents` over its `SystemRecords`, then `dispatch` (see system.ts). */
export {
  DEFAULT_POLL_SETTINGS,
  SYSTEM_ADAPTER_TYPE,
  SYSTEM_EVENT_KINDS,
  SYSTEM_POLL_EVERY_SECONDS,
  systemEvents,
  type Automation,
  type Release,
  type SettledRun,
  type StrandedWait,
  type SystemCursor,
  type SystemEventKind,
  type SystemPollSettings,
  type SystemRecords,
  type UnjudgedArrival,
} from './system';

/** Where the files a component moves are kept, and the memory store for a test. */
export { memoryFileStore, type FileLimits, type ModuleFileStore } from 'module-kit';

/** The modules `listen-fire install` placed, checked against `lf.lock` (docs/contracts/module-lock.md). */
export {
  InstalledModuleRefused,
  loadInstalledModules,
  loadVerifiedModules,
  lockEntryText,
  nodeModulesIn,
  verifyLockEntry,
  type InstalledLoading,
  type InstalledRefusalCode,
  type ModuleVerdict,
  type RoleChoice,
  type VerifiedModule,
} from './installed';
export type { HostModels, ModuleHostLending, NodeRole } from 'module-kit/component_host';

/** A module `listen-fire add` placed as a Node program, started with a token of its own, and what the product's doors ask of a token. */
export { budgetRefusal, modelsRefusal, startInstalledNodeModule, startedModuleOf, type NodeModuleStart, type StartedModuleHolder, type StartedNodeModule } from './node_module';

/** A role module wired by hand: a component loaded from bytes the product holds (`loadRoleBytes`), made what
 *  `createEmbeddedHost` takes (`packagedRole`), or the engine's object over one role alone. */
export { loadRoleBytes, type RoleComponent, type RoleLoading } from 'module-kit/component_role_host';
export { MODELS_ROLE_EMPTY, fileStoreOverRole, hostModelsOverRole, judgeOverRole, modelsOverRole, ocrOverRole, packagedRole, type PackagedRole } from './roles';

/** A program a tenant saved: its source, the release it was checked under,
 *  and the check's plan of each of its listens, read once on save; from
 *  0.18.2 also the check's type of each node's field, which a listen's
 *  stated landing is read by. One saved before has none: a landing whose
 *  field borrows a type from a system cannot be read until it is saved
 *  again. */
export interface SavedProgram {
  name: string;
  source: string;
  languageVersion: NonNullable<RunInput['languageVersion']>;
  listens: ListenPlan[];
  landingTypes?: LandingTypes;
}

/** A tenant's connection as stored: the name a movement imports it by, the
 *  module's adapter type, and the credential's id in the secrets (absent for
 *  a module that declares none). */
export interface StoredConnection {
  name: string;
  adapterType: string;
  credentialRef?: string;
}

/** A run kept between its segments: what it is re-entered with. Where it
 *  stands is its run row in the run host's store (`RunRowStore.runStatus`),
 *  written in the same write as the park or the step's end that moves it. */
export interface EmbeddedRun {
  runId: string;
  tenant: string;
  program: string;
  movement: string;
  input: Omit<RunInput, 'runId'>;
  spentMicrodollars: number;
}

/** Where a run stands, as its run row says. */
export type EmbeddedRunStatus = 'running' | 'parked' | 'completed' | 'failed';
const RUN_STATUSES: readonly EmbeddedRunStatus[] = ['running', 'parked', 'completed', 'failed'];

/** Where an embedded host keeps what outlives one call. Over a database, each
 *  family is a table; `runHost` must pass the store contract suite
 *  (public/testing). */
export interface EmbeddedHostStore {
  connections: {
    put(tenant: string, connection: StoredConnection): Promise<void>;
    remove(tenant: string, name: string): Promise<void>;
    list(tenant: string): Promise<StoredConnection[]>;
  };
  programs: {
    put(tenant: string, program: SavedProgram): Promise<void>;
    list(tenant: string): Promise<SavedProgram[]>;
  };
  runs: {
    put(run: EmbeddedRun): Promise<void>;
    get(runId: string): Promise<EmbeddedRun | null>;
    /** Every run kept of the tenant's program, finished or not. Needed by
     *  `unfinishedRuns` alone, which fails naming it when it is absent. */
    list?(input: { tenant: string; program: string }): Promise<EmbeddedRun[]>;
    /** Stamp the run as one to cancel. A stamp is never taken back. Needed,
     *  with `cancelRequested`, by `cancel` alone. */
    requestCancel?(input: { runId: string }): Promise<void>;
    /** Whether the run is stamped. Read when a run's step asks whether it
     *  was cancelled; absent, no run is cancelled, as before. */
    cancelRequested?(input: { runId: string }): Promise<boolean>;
  };
  /** Parked leaves, joins, timers, waits and the arrivals they read, run
   *  leases, queued work, pinned texts, and each run's row: a park marks its
   *  run parked, and the step that ends a run settles it, in the same write.
   *  A delivery is kept in one write (`keepDelivery`), with a `fire_event`
   *  row per run it starts; a run takes its receipt in the write that starts
   *  it (`startArrivalRun`), and its row is done once it ran (`completeKey`).
   *  A delivery whose runs did not all start inside `dispatch` has its
   *  provider id forgotten (`forgetDeliveryId`), so its sender's retry is
   *  kept again. */
  runHost: RunHostStore & RunRowStore & ArrivalRunStore & Pick<DeliveryRowStore, 'keepDelivery' | 'completeKey' | 'forgetDeliveryId'>;
}

/** A secrets backend a connect can store a new credential in. */
export interface ConnectableSecrets extends SecretsBackend {
  put(ref: string, fields: SecretFields): unknown;
}

/** What a run may consume: the segment limits, the cost cap, and how long one
 *  segment may take (docs/contracts/run-limits.md). An absent one is the
 *  engine's default; the cost cap's default is none. */
export interface EmbeddedRunLimits extends SegmentLimits {
  costCapMicrodollars?: number;
  maxSegmentSeconds?: number;
  /** The most statements a run's step makes between two asks of whether it
   *  was cancelled, a whole number from 1 (docs/contracts/host-families.md,
   *  `control.cancel`). Default: 256. */
  cancelCheckEvery?: number;
  /** How often, at most, one of those asks reads the run's cancel stamp from
   *  the store, in seconds: a stamp another process made is seen up to this
   *  late. Default: 3. */
  cancelReadEverySeconds?: number;
  /** How old, in seconds, a connected system's description may be when a
   *  run starts: an older one is described again first. Default: 3600. */
  describedForRunSeconds?: number;
  /** The same while an author edits (`{ purpose: 'editing' }`). Default: 300. */
  describedForEditingSeconds?: number;
  /** A description this young, in seconds, counts as fetched just now
   *  (`{ purpose: 'now' }`, and every save). Default: 5. */
  describedJustNowSeconds?: number;
  /** How long, in seconds, a connected system that failed to describe is
   *  not asked again by a run or while editing: the run goes on with the
   *  description the host has. A save and an editor's load ask again once
   *  `describedJustNowSeconds` have passed. Default: 60. */
  describedAfterFailureSeconds?: number;
}

/**
 * Who asks for a tenant's catalog, which says how old each connected
 * system's description may be: a run as it starts (`run`, an hour by
 * default), an editor checking or offering fields as the author types
 * (`editing`, five minutes), or an editor loading and every save (`now`,
 * fetched then). A system's description is all a check knows of it, so this
 * is how soon a change made in the system reaches a check.
 */
export type CatalogPurpose = 'run' | 'editing' | 'now';

/** A read of a tenant's catalog: `purpose` says how old a description it
 *  asks about may be (none: any age, so only a system never described is
 *  described); `uses`, when given, names the connections it asks about (a
 *  run's program's), and every other stays as it is, however old. */
interface CatalogRead {
  purpose?: CatalogPurpose;
  uses?: ReadonlySet<string>;
  /** Describe each connection it asks about again, whatever its age (a check in the background). */
  again?: boolean;
}

type CheckCacheEntry = NonNullable<CheckCacheSlot['kept']>;

/**
 * A module the host installs from a package (`@lf/slack`): a program connects
 * it by the package's name (``connect `@lf/slack` ``), as on every host, so a
 * program written for listen-fire runs here unchanged. A module of the host's
 * own, registered bare, is connected as `#` and its adapter type (`connect #crm`).
 */
export interface PackagedModule {
  module: AdapterModuleDefinition<LentFiles>;
  package: string;
}

export type { PackagedPlugin } from './plugins';

export interface EmbeddedHostOptions {
  /** Every module a tenant may connect: the host's own bare, a packaged one
   *  with its package's name. A stored connection names its module by adapter
   *  type, so the same list loads it again after a restart. */
  modules: readonly (AdapterModuleDefinition<LentFiles> | PackagedModule | PackagedPlugin | PackagedRole)[];
  /** Default: in memory, gone when the process exits. */
  store?: EmbeddedHostStore;
  /** Where each connection's credential is kept. Default: in memory. */
  secrets?: ConnectableSecrets;
  /** Which build of the engine file this process runs. `'speed'` (the
   *  default, and what loads with no option) is the file built for run
   *  speed; `'small'` is the same engine built for a download about 40% smaller
   *  (gzipped), that runs a program about 1.4 times slower. Both give the same
   *  results and traces. The choice is the process's, not this host's: the
   *  engine is loaded once per process, so every host in it, and the checker,
   *  use the build named last. Read in Node only. */
  engineBuild?: EngineBuild;
  /** The engine's other slots: models, files, write locks, a trace. */
  engine?: Omit<InProcessHostOptions, 'adapters' | 'credentials' | 'park' | 'clock'>;
  limits?: EmbeddedRunLimits;
  /** How many passed checks the host keeps between runs, so a program run
   *  again on the same catalog is not checked again before it runs (each
   *  kept by the program's text, its pin, the catalog's content and the
   *  engine's release); the oldest goes first. A whole number of at least
   *  1. Default: 1000. */
  checksKept?: number;
  /** The clock runs read and timers are due by. Default: the wall clock. */
  now?: () => Date;
  /** What a loaded module's context holds beyond its tenant and credential.
   *  Default: a log that keeps only warnings and errors, no files, state in
   *  memory per connection, answers validated outside production. */
  moduleHost?: (input: { tenant: string; connection: string }) => Partial<Omit<ModuleHost, 'tenant' | 'credential' | 'moduleState' | 'fileStore' | 'fileLimits'>>;
  /** Where a module that keeps state keeps it, by tenant, the credential's
   *  state id (which this host makes, in the credential's field
   *  `lf_state_id`) and the module's package. Default: in memory, gone when
   *  the process exits. */
  moduleState?: ModuleStateStore;
  /** Where the files a component moves are kept, one call at a time, each naming the tenant whose
   *  file it is. Required when a module declares `files`: `createEmbeddedHost` refuses without it.
   *  A file a vendor owns never reaches this store: the kit refuses a component's read of it first. */
  fileStore?: ModuleFileStore;
  /** The numbers that bound a call's files; each one not given is the number `listen-fire` itself holds. */
  fileLimits?: Partial<FileLimits>;
  /** The numbers that bound a `jwtBearer` credential's token, by their
   *  `LF_TOKEN_*` names (docs/contracts/adapter-protocol.md). One not given
   *  here is read from the environment, else its default; read once, and a
   *  value that cannot be read refuses `createEmbeddedHost` by name. */
  tokenSettings?: Readonly<Record<string, string | number>>;
  /** Honour a `jwtBearer` credential's own `oauth_token_url`. Default off: that field is the tenant's on a host that
   *  serves many tenants, so a credential whose field differs from the module's declared token address is refused by
   *  name. Set only by the embedding program's own code: `createEmbeddedHost({ allowTokenAddressOverride: true })`
   *  then takes the field as the operator's own typed address (https, or http to this machine), and what a tenant
   *  types is the program's to bound. */
  allowTokenAddressOverride?: boolean;
  /** Where the host says what it did not run: an arrival a listen's judge
   *  could not decide, one that fits no node its listens state, a listen
   *  this host does not fire as written, a program it cannot read, a
   *  redelivery. Default: the console's warnings. */
  log?: Pick<ModuleLog, 'warn'>;
}

/** One `jwtBearer` declaration as `tokenDeclarationOf` answers it. */
export interface TokenDeclaration {
  credential: string;
  /** The module the declaration is approved for: its package, else its name. */
  module: string;
  /** The declaration as the host holds it, after `oauthTokenUrl`. */
  declaration: JwtBearerCredential;
  /** The text the digest is taken over. */
  canonical: string;
  digest: string;
  /** What the program stores on the credential to approve it. */
  fields: Record<string, string>;
}

/** What a save answers: saved, or the checker's reasons why not. */
export type SaveAnswer = { saved: true; listens: number } | { saved: false; problems: string[] };

/** A saved program checked again (`recheck`): whether it still checks, and
 *  every diagnostic of the check, warnings included. */
export interface RecheckAnswer {
  checks: boolean;
  diagnostics: CheckAnswer['diagnostics'];
}

/** What one segment of a run came to. `parked`: it waits, and a later `tick`
 *  (or nothing, for a limit pause) steps it on. */
export interface EmbeddedRunOutcome {
  runId: string;
  tenant: string;
  program: string;
  movement: string;
  outcome:
    | {
        ok: true;
        writes: MovementWriteRecord[];
        spentMicrodollars: number;
        parked: boolean;
        /** What the function returned (`MovementRunResult.returned`); absent when it returned nothing or parked. */
        returned?: unknown;
        /** Why a returned value has no plain form (`MovementRunResult.returnedUnwritable`). */
        returnedUnwritable?: string;
      }
    | { ok: false; error: string };
}

/** A run that has not finished, as `unfinishedRuns` lists it: read from the
 *  store alone. `sourceHash` names the text it runs (`sha256:` and the hex of
 *  its UTF-8 bytes), so a run of a program's old text tells from one of its
 *  new. `startedAt` is when it fired. `waitsFor` is each place it is parked
 *  at: a timer with the time it wakes, an `await` of a record that arrives,
 *  a pause at a limit. */
export interface UnfinishedRun {
  runId: string;
  program: string;
  movement: string;
  state: 'waiting' | 'running';
  languageVersion: EmbeddedRun['input']['languageVersion'];
  sourceHash: string;
  startedAt: string;
  waitsFor: Array<{ reason: ParkReason; wakeAt?: string }>;
}

/** What a `cancel` did: `cancelled`, a waiting run, now ended; `cancelRequested`,
 *  a run in a step, stamped, which stops at its step's next ask whether it was
 *  cancelled; or nothing, for a run that had finished or that the tenant has
 *  not. */
export type CancelAnswer = 'cancelled' | 'cancelRequested' | 'alreadyFinished' | 'noSuchRun';

/** An arrival a listen could not judge (its filter reads a field the module
 *  could not read, or a record the arrival does not carry): it ran nothing
 *  for that listen, and the listen's other arrivals and the arrival's other
 *  listens were judged as usual. listen-fire keeps the same fact, which
 *  `@lf/system` reports as `Arrival Not Judged`. */
export interface ArrivalNotJudged {
  program: string;
  movement: string;
  /** The listen, as its receipts name it (`listenPipeline`). */
  pipeline: string;
  /** The arrival, as its receipt names it (`arrivalReceiptKey`). */
  arrival: string;
  edge: string;
  /** The module it arrived from. */
  adapterType: string;
  identity: string;
  recordId?: string;
  /** What landed, as its module reported it: keep it with the fact, so a
   *  module knows its own landings (`@lf/system` its own `Arrival Not
   *  Judged` events, by their `Kind`). */
  landing: Exclude<Arrival, { gone: true }>['landing'];
  /** Why the listen's judge could not decide it. */
  reason: string;
  /** The delivery it came in, as this host's store keeps it. */
  deliveryId: string;
}

/** What one delivery came to: the outcome of each run it started or woke,
 *  one per segment, and each arrival a listen could not judge. */
export interface DispatchOutcome {
  runs: EmbeddedRunOutcome[];
  notJudged: ArrivalNotJudged[];
}

/** What a module of `adapterType` says arrived for a tenant on its
 *  listenable edges. `connection` names the connection it came for; absent,
 *  it is the module's own install's and reaches every connection's listens.
 *  `id` is the provider's id for the delivery, when it gives one: a second
 *  delivery under it, from the same module for the same connection, runs
 *  nothing. */
export interface Delivery {
  adapterType: string;
  connection?: string;
  id?: string;
  arrivals: readonly Arrival[];
}

export interface EmbeddedHost {
  /** Connect `module` for `tenant` under `name` (the name its movements
   *  import), over `credential`; replaces a connection of that name. */
  connect(tenant: string, connection: { name: string; module: AdapterModuleDefinition<LentFiles>; credential?: SecretFields }): Promise<void>;
  disconnect(tenant: string, name: string): Promise<void>;
  /** The `jwtBearer` declarations of `module` as the person who connects it
   *  must see them, each with its digest and the three fields the program
   *  stores on the credential (`lf_token_declaration`, `lf_token_key_field`,
   *  `lf_token_kept_fields`): the host makes no token from a declaration whose
   *  digest the credential does not hold. `oauthTokenUrl` is the token address
   *  the credential's own `oauth_token_url` field will replace the declared one
   *  with, which the digest covers; it is refused unless `allowTokenAddressOverride` is on. The embedding program is the one that
   *  approves: it shows the declaration (the token address and its host above
   *  all) to a person, or to whatever review its operator chose, and stores
   *  the three fields only on a yes. Storing them unread approves unread. */
  tokenDeclarationOf(module: AdapterModuleDefinition<LentFiles>, options?: { oauthTokenUrl?: string }): TokenDeclaration[];
  /** The tenant's schema changed (a field added, an option renamed): its
   *  catalog is rebuilt on next use. A connect or disconnect does this itself. */
  schemaChanged(tenant: string): void;
  /** What the tenant's programs are checked and run against, each connected
   *  system's description no older than `purpose` allows. With no purpose,
   *  a description of any age is used, as before 0.18.3: only a system the
   *  host has not described since its connect or `schemaChanged` is
   *  described. */
  catalog(tenant: string, read?: { purpose?: CatalogPurpose }): Promise<CatalogSnapshot>;
  /** Check a program against the tenant's catalog; save it if clean. A
   *  listen this host would not fire as written is refused by name: one whose
   *  earlier hop only listen-fire lists. */
  save(tenant: string, program: { name: string; source: string }): Promise<SaveAnswer>;
  /** Check a saved program again, for a host to call in the background
   *  (after it is told a system's schema changed, or on a timer of its own):
   *  the systems the program uses are described again, whatever their age,
   *  the program is checked, and the kept check is replaced. Every
   *  diagnostic of the check; `checks: false` when it no longer checks, and
   *  its next run is then refused before it starts. Starts no run and
   *  changes no saved text. Null for a program the tenant has not saved. */
  recheck(tenant: string, program: { name: string }): Promise<RecheckAnswer | null>;
  /** One delivery, kept in one write as listen-fire keeps it: its arrivals
   *  logged for the runs awaiting them, and the waits opened for each run it
   *  starts from the mark before them, so any other arrival of the delivery
   *  may answer its run's `await new` and its own trigger never does. Then
   *  every listen of the tenant's programs on whose last edge an arrival
   *  landed, on the connection it came for, that the listen's judge fires,
   *  runs, one outcome each; and the runs the arrivals woke step on, one
   *  outcome per segment. A listen runs an arrival once: a redelivery of it
   *  runs nothing (its receipt), and so does a second delivery under the
   *  same `id`. One the judge cannot decide runs nothing for that listen, and
   *  is answered in `notJudged` (and said once per delivery, `log`). So does
   *  an arrival that does not fit the node a listen states its landing is
   *  (`-[:Requests]-><Payment>`), said when no listen on its edge took it; a
   *  listen this host does not fire as written; and a program it cannot
   *  read, which the others' listens do not wait on. A delivery it cannot
   *  route throws, naming why, and keeps nothing: from a module the host
   *  does not have, for a connection the tenant does not hold, with an
   *  arrival that is none, or with one naming no `key` off a record. An
   *  arrival no live wait reads is forgotten by a later `tick` once no
   *  running step could still read it. Each run it starts is a row kept in that write: one that does not start
   *  here (a store write failed) makes `dispatch` throw, naming it, and
   *  `tick` starts it once a run lease has passed; the delivery's `id` is
   *  forgotten, so its sender's retry is kept again. */
  dispatch(tenant: string, delivery: Delivery): Promise<DispatchOutcome>;
  /** Run one program now: an Invocation lands on the manual unit's
   *  `Invocations`, `text` its `Text` (listen-fire's `listen-fire run <movement> --text`),
   *  and every listen of the program on it that fires runs. None, when the
   *  program is not saved or declares no such listen. `readsReturned`: each
   *  outcome this call hands back carries what its function returned
   *  (`returned`, or `returnedUnwritable` saying why it has none), as
   *  `runMovement` answers it; absent, nothing is asked. What the host keeps
   *  of a run never carries it, and a run that waits and finishes later, on
   *  a `tick`, hands back none. `seed`: what the runs it starts draw at
   *  random from (`Number.random`, `List.shuffle`, `List.sample`), a whole
   *  number from 0 to 2^53 - 1, to repeat a run; absent, each run gets a
   *  fresh one. Either way the run's facts keep it. */
  run(tenant: string, request: { program: string; text?: string; readsReturned?: boolean; seed?: number }): Promise<EmbeddedRunOutcome[]>;
  /** Start every run a delivery queued that its `dispatch` did not (once a
   *  run lease has passed since it), and step on every run whose timer is
   *  due by `now`, every run woken by an arrival, and every run that owes a
   *  race an earlier step left unsettled: one outcome per segment. First it
   *  forgets the logged arrivals no live wait reads and no running step
   *  could still read (`sweepArrivals`), and the identities whose module's
   *  re-send window has passed. */
  tick(now?: Date): Promise<EmbeddedRunOutcome[]>;
  /** The runs of the tenant's program `program` that have not finished:
   *  waiting, or in a step now. Reads the store only: it parses no program
   *  and starts no run. `save` touches no run, so a program saved again
   *  lists the runs of its old text beside those of its new. */
  unfinishedRuns(tenant: string, program: string): Promise<UnfinishedRun[]>;
  /** Cancel the tenant's run `runId`. A waiting run is ended in the store, as
   *  `listen-fire cancel` ends one (failed, "Cancelled by an operator"), and
   *  nothing it waited for wakes it again; its text is never read, so a run
   *  of any release is cancelled. A run in a step is stamped, and stops
   *  before its next request, within `limits.cancelCheckEvery` statements,
   *  leaving the same record. A run it fired is its own, and runs on. */
  cancel(tenant: string, runId: string): Promise<CancelAnswer>;
}

/** Where each engine part a role fills comes from: the role module given, else the product's own object, never both. */
const ROLE_PARTS = { models: 'engine.llm.extractCall', judge: 'engine.llm.arbitrateEntities', files: 'fileStore', ocr: 'moduleHost().ocr' } as const;

/**
 * The engine's parts the role modules fill, beside the product's own: one module in each role, and a role
 * module beside the product's object for the same part is refused, so neither is dropped unseen. A run that asks
 * a model when nothing fills the models role fails in listen-fire's words, naming how to fill it.
 */
function filledRoles(roles: readonly PackagedRole[], options: EmbeddedHostOptions): { llm: Partial<EngineHost['llm']>; fileStore: ModuleFileStore | undefined; ocr: ModuleHost['ocr'] } {
  const seen = new Map<PackagedRole['role'], string>();
  for (const { role, package: name } of roles) {
    const earlier = seen.get(role);
    if (earlier !== undefined) throw new Error(`createEmbeddedHost was given two modules that fill the ${role} role, ${shown(earlier)} and ${shown(name)}: a host runs one module in each role. Keep one of them.`);
    seen.set(role, name);
  }
  const llm: Partial<EngineHost['llm']> = { ...options.engine?.llm };
  let fileStore = options.fileStore;
  let ocr: ModuleHost['ocr'];
  const twice = (role: PackagedRole) => new Error(`createEmbeddedHost was given ${shown(role.package)} and ${ROLE_PARTS[role.role]}: pass one of them`);
  for (const role of roles) {
    switch (role.role) {
      case 'models':
        if (llm.extractCall !== undefined) throw twice(role);
        llm.extractCall = pricedModels({ extractCall: role.extractCall }).extractCall;
        break;
      case 'judge':
        if (llm.arbitrateEntities !== undefined) throw twice(role);
        llm.arbitrateEntities = role.arbitrateEntities;
        break;
      case 'files':
        if (fileStore !== undefined) throw twice(role);
        fileStore = role.fileStore;
        break;
      case 'ocr': {
        // A module's read is charged to the call being served, which rides that call's answer to its run.
        const { read } = role.ocr;
        ocr = {
          read: async (input) => {
            const { text, pages, cost } = await read(input);
            cost.forEach(reportRunCostLine);
            return { text, pages };
          },
        };
        break;
      }
      default:
        return role satisfies never;
    }
  }
  llm.extractCall ??= {
    call: async () => {
      throw new Error(MODELS_ROLE_EMPTY);
    },
  };
  return { llm, fileStore, ocr };
}

const WARNINGS_ONLY: ModuleLog = {
  debug: () => {},
  info: () => {},
  warn: (message, meta) => console.warn(message, meta ?? {}),
  error: (message, meta) => console.error(message, meta ?? {}),
};

/** The host over `options` (see the file's head). */
export function createEmbeddedHost(options: EmbeddedHostOptions): EmbeddedHost {
  // Read only by a run that asks for what its function returned: a setting of
  // nonsense refuses the host here, not that run.
  assertMaxReturnedDepthConfigured();
  if (options.engineBuild !== undefined) useEngineBuild(options.engineBuild);
  if (options.fileLimits !== undefined) checkFileLimits(options.fileLimits);
  const keptChecks = new KeptChecks({ limit: options.checksKept ?? CHECKS_KEPT });
  const now = options.now ?? (() => new Date());
  const log = options.log ?? WARNINGS_ONLY;
  const store = options.store ?? memoryEmbeddedHostStore({ now: () => now().getTime() });
  const vault = options.secrets ?? createMemoryVault();
  const moduleState = options.moduleState ?? memoryModuleState();
  // What every module is lent, and the host's own deletes, through the same checks.
  const keptState = limitedModuleState(moduleState);
  const packagedPlugins: PackagedPlugin[] = [];
  const registered: Array<{ module: AdapterModuleDefinition<LentFiles>; package: string | undefined }> = [];
  const roles: PackagedRole[] = [];
  for (const entry of options.modules) {
    if ('plugin' in entry) packagedPlugins.push(entry);
    else if ('role' in entry) roles.push(entry);
    else registered.push('package' in entry ? entry : { module: entry, package: undefined });
  }
  const filled = filledRoles(roles, options);
  const { fileStore } = filled;
  const pluginEntries = pluginTable(packagedPlugins);
  if (packagedPlugins.length > 0 && options.engine?.llm?.transforms !== undefined) {
    throw new Error(`createEmbeddedHost was given plugin modules (${packagedPlugins.map((held) => shown(held.package)).join(', ')}) and engine.llm.transforms: pass one of them`);
  }
  for (const { plugin, package: name } of packagedPlugins) {
    if (plugin.movesFiles === true && fileStore === undefined) throw new Error(noFileStoreRefusal(shown(name)));
  }
  const pluginPlugins = new Map<string, InProcessPluginModule>();
  const modules = new Map<string, AdapterModuleDefinition<LentFiles>>();
  const holders = new Map<string, string>();
  for (const { module, package: name } of registered) {
    const adapterType = module.manifest.adapterType;
    const holder = name ?? adapterType;
    const earlier = holders.get(adapterType);
    // A loaded module wrote its own adapter type, and its bytes may come from a registry.
    if (earlier !== undefined) throw new Error(`two modules have the adapter type "${shown(adapterType)}": ${shown(earlier)} and ${shown(holder)}. Keep one of them.`);
    holders.set(adapterType, holder);
    modules.set(adapterType, module);
    if (module.movesFiles === true && fileStore === undefined) throw new Error(noFileStoreRefusal(shown(name ?? module.name)));
  }
  const packages = new Map(registered.flatMap(({ module, package: name }) => (name !== undefined ? [[module.manifest.adapterType, approvedModuleName(name)] as const] : [])));
  const tokenSettings: TokenSettings = { ...tokenSettingsOf((name) => options.tokenSettings?.[name] ?? process.env[name]), allowTokenAddressOverride: options.allowTokenAddressOverride === true };
  /** The name a module's jwtBearer declaration is approved for: its package, as listen-fire names an installed one, else its name. */
  const approvedFor = (module: AdapterModuleDefinition<LentFiles>): string => packages.get(module.manifest.adapterType) ?? module.name;
  /** listen-fire's rules on what a module's credentials may declare, for code run in this process. */
  const refuseDeclared = (module: AdapterModuleDefinition<LentFiles>): void =>
    refuseDeclarations(
      { module: module.name, package: approvedFor(module), reaching: { kind: 'inProcess' }, methods: module.manifest.methods, settings: (module.settings ?? []).map((setting) => setting.name), positionArgs: (module.manifest.positionArgs ?? []).map((arg) => arg.name) },
      module.credentials,
      tokenSettings,
    );
  const {
    cancelCheckEvery,
    cancelReadEverySeconds = STAMP_READ_EVERY_SECONDS,
    describedForRunSeconds = DESCRIBED_FOR_RUN_SECONDS,
    describedForEditingSeconds = DESCRIBED_FOR_EDITING_SECONDS,
    describedJustNowSeconds = DESCRIBED_JUST_NOW_SECONDS,
    describedAfterFailureSeconds = DESCRIBED_AFTER_FAILURE_SECONDS,
    ...limits
  } = options.limits ?? {};
  /** How old a connected system's description may be when `purpose` asks for the catalog. */
  const describedWithinMs = (purpose: CatalogPurpose): number => {
    switch (purpose) {
      case 'run':
        return describedForRunSeconds * 1000;
      case 'editing':
        return describedForEditingSeconds * 1000;
      case 'now':
        return describedJustNowSeconds * 1000;
      default: {
        const unknown: never = purpose;
        throw new Error(`unhandled catalog purpose ${String(unknown)}`);
      }
    }
  };
  const stampReadEveryMs = cancelReadEverySeconds * 1000;
  // Every segment's, not kept on the run: a host started with another asks by its own.
  const askedEvery = cancelCheckEvery !== undefined ? { cancelCheckEvery } : {};
  // The run host's `manual` unit, unless a module of that type replaces it.
  const manualUnit = modules.has(MANUAL) ? undefined : manualAdapter();
  // The same for `system`: the host's own events, which the embedder hands in (`systemEvents`).
  const systemUnit = modules.has(SYSTEM_ADAPTER_TYPE) ? undefined : systemAdapter();
  /** The in process unit an adapter type names, unless a module of that type replaces it. */
  const unitOf = (adapterType: string): Adapter | undefined => (adapterType === MANUAL ? manualUnit : adapterType === SYSTEM_ADAPTER_TYPE ? systemUnit : undefined);
  type Loaded = { module: AdapterModuleDefinition<LentFiles>; instance: InProcessAdapterModule };
  /** A load, and the version of the vault record it was built from: a record another process stored again no longer matches it. */
  type Built = { entry: Loaded; hasStateId: boolean; record: { version: string | undefined } };
  const loaded = new Map<string, Promise<Built>>();
  // Work on one connection's credential record runs one at a time: a load making its state id, a connect, a disconnect.
  const queues = new Map<string, Promise<unknown>>();
  const ordered = <T>(key: string, body: () => Promise<T>): Promise<T> => {
    const run = (queues.get(key) ?? Promise.resolve()).then(body);
    const tail = run.catch(() => undefined);
    queues.set(key, tail);
    // A queue nothing waits on is dropped.
    void tail.then(() => queues.get(key) === tail && queues.delete(key));
    return run;
  };
  // The connections a warning was given for since their last good load or connect.
  const warnedNoStateId = new Set<string>();
  // Each tenant's last catalog, and its JSON, which a rebuild from unchanged descriptions returns again.
  // `builtFrom`: the tenant's `describedVersions` when it was built; a description of its own fetched since makes it old.
  const catalogs = new Map<string, { snapshot: CatalogSnapshot; text: string; builtFrom: number }>();
  const describedVersions = new Map<string, number>();
  const describedVersionOf = (tenant: string): number => describedVersions.get(tenant) ?? 0;
  // The connections each saved program's text uses (`usesOf`), by tenant and content; undefined: every one.
  const uses = new Map<string, ReadonlySet<string> | undefined>();
  const usesKey = (tenant: string, saved: SavedProgram): string => JSON.stringify([tenant, contentKeyOf(saved)]);
  /** Note the connections `entry`, a check of `saved`'s text, read. */
  const noteUses = (tenant: string, saved: SavedProgram, entry: CheckCacheEntry | undefined): void => {
    const key = usesKey(tenant, saved);
    uses.delete(key);
    if (uses.size >= (options.checksKept ?? CHECKS_KEPT)) uses.delete(uses.keys().next().value ?? '');
    uses.set(key, entry?.systems === undefined ? undefined : new Set(entry.systems.map(({ connection }) => connection)));
  };
  // A run's first segment takes no lease: each step holds its arrival mark
  // here instead, so a tick's sweep keeps what it may yet read.
  const marks = heldMarks();
  /** Where the run stands, or null for a run the host never started. */
  const statusOf = async (runId: string): Promise<EmbeddedRunStatus | null> => {
    const status = await store.runHost.runStatus({ runId });
    if (status === null) return null;
    return RUN_STATUSES.find((known) => known === status) ?? fail(`run ${runId} has status ${JSON.stringify(status)}, which this host never writes`);
  };

  /** Settle a run outside a step's end: its first segment's end, or a
   *  failure the drain's rules record. A run already settled stays so. */
  const settleRun = async (run: EmbeddedRun, settle: RunSettle): Promise<void> => {
    const status = await statusOf(run.runId);
    if (status !== 'running' && status !== 'parked') return;
    await store.runHost.parks.commitSegment({ runId: run.runId, teamId: run.tenant, resumed: null, joins: [], parks: [], settle });
  };

  /** What the store keeps of a run's end: never what its function returned,
   *  which only the caller of the call that ran it is handed. */
  const settled = (status: 'completed' | 'failed', outcome: EmbeddedRunOutcome['outcome']): RunSettle => ({ status, outcome: keptOf(outcome), at: now().toISOString() });

  // The runs this process stamped: its own steps learn of the stamp from
  // memory at every ask; a stamp another process made is read from the store.
  const stampedHere = new Set<string>();
  // Only a segment running here reads that memory, and the store holds the
  // stamp for any later one, so an id is kept for as long as a segment of its
  // run is running here and no longer.
  const segmentsHere = new Map<string, number>();
  const inSegment = async <T>(runId: string, body: () => Promise<T>): Promise<T> => {
    segmentsHere.set(runId, (segmentsHere.get(runId) ?? 0) + 1);
    try {
      return await body();
    } finally {
      const running = (segmentsHere.get(runId) ?? 1) - 1;
      if (running > 0) segmentsHere.set(runId, running);
      else {
        segmentsHere.delete(runId);
        stampedHere.delete(runId);
      }
    }
  };
  const stampedInStore = async (runId: string): Promise<boolean> => {
    const read = store.runs.cancelRequested;
    if (read === undefined) return false;
    try {
      return await read({ runId });
    } catch {
      // A read fault never stops a healthy run.
      return false;
    }
  };
  const stamped = async (runId: string): Promise<boolean> => stampedHere.has(runId) || (await stampedInStore(runId));

  /** What one segment of a run answers when the engine asks whether it was
   *  cancelled: from memory each time, from the store at most once per
   *  `limits.cancelReadEverySeconds` (a stamp made in another process is seen that
   *  late), and once true, true. A store that keeps no stamps cancels no
   *  run, and its runs are not asked. */
  const cancelGateOf = (runId: string): EngineHost['control']['cancel'] => {
    if (store.runs.cancelRequested === undefined) return NEVER_CANCELLED;
    let cancelled = false;
    let readAt = -Infinity;
    return {
      cancelled: async () => {
        if (cancelled || stampedHere.has(runId)) return (cancelled = true);
        const at = Date.now();
        if (at - readAt < stampReadEveryMs) return false;
        readAt = at;
        return (cancelled = await stampedInStore(runId));
      },
      cancelledNow: async () => (cancelled = cancelled || (await stamped(runId))),
    };
  };

  /** The run's gate, asked before the one the embedder gave, if it gave one. */
  const controlFor = (runId: string): EngineHost['control'] => {
    const own = cancelGateOf(runId);
    const given = options.engine?.control?.cancel;
    if (given === undefined) return { cancel: own };
    if (own === NEVER_CANCELLED) return { cancel: given };
    return {
      cancel: {
        cancelled: async (input) => (await own.cancelled(input)) || (await given.cancelled(input)),
        cancelledNow: async (input) => (await own.cancelledNow(input)) || (await given.cancelledNow(input)),
      },
    };
  };

  const runHost: RunHost = {
    store: store.runHost,
    runs: {
      cancelRequest: async ({ runId }) => ((await stamped(runId)) ? { reason: null } : null),
      markFailed: async ({ runId, message }) => {
        const run = await store.runs.get(runId);
        if (run !== null) await settleRun(run, settled('failed', { ok: false, error: message }));
      },
    },
  };

  const moduleOf = (adapterType: string): AdapterModuleDefinition<LentFiles> => {
    const module = modules.get(adapterType);
    if (module === undefined) throw new Error(`no module for adapter type "${adapterType}": add it to the host's modules`);
    return module;
  };

  /** Gives a connection of an earlier release its state id the first load
   *  of a module that keeps state finds none: the host makes it here and
   *  nowhere else, and stores it on the record with the record's other fields
   *  kept. Ordered with `connect` and `disconnect` of the same connection, and
   *  skipped once the connection is gone. The write names the version it read,
   *  so a record another process changed (or gave an id first) is not
   *  overwritten: the id it holds is the one used. Returns false when no id
   *  could be stored; the load goes on without one and the module's calls that
   *  need state are refused. `version` is the record's version as this step
   *  last read or wrote it, so the load need not read it again; absent when the
   *  step did not read the record. */
  const ensureStateId = (tenant: string, connection: StoredConnection, module: AdapterModuleDefinition<LentFiles>): Promise<IdStep> => {
    const { credentialRef: ref } = connection;
    if (ref === undefined || module.statePackage === undefined) return Promise.resolve({ hasStateId: true });
    const key = connectionKey(tenant, connection.name);
    return ordered(key, async () => {
      try {
        if (!(await store.connections.list(tenant)).some((held) => held.name === connection.name && held.credentialRef === ref)) return { hasStateId: true };
        for (let attempt = 0; attempt < STATE_ID_WRITE_ATTEMPTS; attempt += 1) {
          const record = await vault.resolve(ref);
          if (record === null) return { hasStateId: true };
          if (stateIdIn(record.fields) !== undefined) {
            warnedNoStateId.delete(key);
            return { hasStateId: true, version: record.version };
          }
          const outcome = await vault.writeBack(ref, { [STATE_ID_FIELD]: randomUUID() }, record.version);
          switch (outcome.kind) {
            case 'written':
              warnedNoStateId.delete(key);
              return { hasStateId: true, version: outcome.record.version };
            case 'conflict':
            case 'missing':
              continue;
            case 'not_persisted':
              return { hasStateId: warnNoStateId(key, { tenant, name: connection.name, kind: 'the vault keeps the write for this process only' }) };
            default: {
              const unreachable: never = outcome;
              throw new Error(`unhandled write outcome ${JSON.stringify(unreachable)}`);
            }
          }
        }
        // The last conflict may be the other process's id landing: read once more before giving up.
        const last = await vault.resolve(ref);
        if (last === null || stateIdIn(last.fields) !== undefined) {
          warnedNoStateId.delete(key);
          return { hasStateId: true, ...(last !== null ? { version: last.version } : {}) };
        }
        return { hasStateId: warnNoStateId(key, { tenant, name: connection.name, kind: 'the vault kept changing the record' }) };
      } catch {
        // The vault's error text may quote an address or a key: only its kind is said.
        return { hasStateId: warnNoStateId(key, { tenant, name: connection.name, kind: 'the vault rejected the write' }) };
      }
    });
  };

  const warnNoStateId = (key: string, input: { tenant: string; name: string; kind: string }): false => {
    if (warnedNoStateId.has(key)) return false;
    warnedNoStateId.add(key);
    log.warn(`${shown(input.tenant)}'s connection "${shown(input.name)}" has no state id and none could be stored (${input.kind}): a module that keeps state is refused on it, and the next load tries again`);
    return false;
  };

  /** The connection's module, loaded once per connection for its tenant while
   *  the vault record it was built from is unchanged: another process that
   *  connects again stores a new record, and the next load builds anew. One
   *  that could not be given its state id is not kept, so the next load tries again. */
  const load = async (tenant: string, connection: StoredConnection): Promise<Loaded> => {
    const key = connectionKey(tenant, connection.name);
    const known = loaded.get(key);
    if (known !== undefined) {
      const built = await known;
      if (built.record.version === (await recordVersion(connection.credentialRef))) return built.entry;
      // A load that raced this one may already have replaced it.
      if (loaded.get(key) === known) loaded.delete(key);
      return load(tenant, connection);
    }
    const building = build(tenant, connection);
    loaded.set(key, building);
    const dropIfHeld = () => loaded.get(key) === building && loaded.delete(key);
    building.then((built) => built.hasStateId || dropIfHeld(), dropIfHeld);
    return (await building).entry;
  };

  const recordVersion = async (ref: string | undefined): Promise<string | undefined> => (ref === undefined ? undefined : (await vault.resolve(ref))?.version);

  const build = async (tenant: string, connection: StoredConnection): Promise<Built> => {
    const module = moduleOf(connection.adapterType);
    refuseDeclared(module);
    const idStep = await ensureStateId(tenant, connection, module);
    const { hasStateId } = idStep;
    // After the id step, which may store the record again; before the family reads it.
    const record = { version: 'version' in idStep ? idStep.version : await recordVersion(connection.credentialRef) };
    const declared = module.credentials[0];
    const credential =
      connection.credentialRef === undefined || declared === undefined
        ? noCredential(`${module.name} has no credential for ${tenant}'s connection "${connection.name}"`)
        : secretsCredential({
            name: declared.name,
            ref: connection.credentialRef,
            // Its own per load: a family caches what it read, and a connect stores a new credential (and state id) under the same ref.
            secrets: createSecretsFamily({ backend: followingOwnWrites(vault, record) }),
            module: module.name,
            ...(declared.kind === 'oauth2' ? { oauth2: { declaration: declared } } : {}),
            ...(declared.kind === 'jwtBearer'
              ? { jwtBearer: { declaration: declared, approvedFor: approvedFor(module), settings: tokenSettings, userAgent: `listen-fire/${ENGINE_VERSION}` } }
              : {}),
          });
    const instance = adapterInProcess(module, {
      log: WARNINGS_ONLY,
      files: refusingFiles(`this host keeps no files for ${module.name}`),
      kv: memoryKv(),
      validateResults: inProcessValidationDefault(process.env),
      // Charged to the call being served, so what a step's call spent rides that call's answer to its run.
      spend: { charge: (line) => reportRunCost({ source: { kind: 'adapter', name: line.label }, microdollars: line.microdollars }) },
      ...(filled.ocr !== undefined ? { ocr: filled.ocr } : {}),
      ...options.moduleHost?.({ tenant, connection: connection.name }),
      tenant,
      credential,
      moduleState: keptState,
      ...(fileStore !== undefined ? { fileStore } : {}),
      ...(options.fileLimits !== undefined ? { fileLimits: options.fileLimits } : {}),
    });
    return { entry: { module, instance }, hasStateId, record };
  };

  /** The plugin module a tenant calls, loaded once per tenant: nothing it declares is a credential, so one instance serves every run. */
  const pluginInstanceOf = (tenant: string, entry: PluginEntry): InProcessPluginModule => {
    const key = `${connectionKey(tenant, entry.package)}`;
    const known = pluginPlugins.get(key);
    if (known !== undefined) return known;
    const instance = pluginsInProcess(entry.definition, {
      log: WARNINGS_ONLY,
      files: refusingFiles(`this host keeps no files for ${entry.package}`),
      kv: memoryKv(),
      validateResults: inProcessValidationDefault(process.env),
      // As an adapter's: charged to the call being served, which the plugin call's meter counts for its run.
      spend: { charge: (line) => reportRunCost({ source: { kind: 'adapter', name: line.label }, microdollars: line.microdollars }) },
      ...(filled.ocr !== undefined ? { ocr: filled.ocr } : {}),
      ...options.moduleHost?.({ tenant, connection: entry.package }),
      tenant,
      credential: noCredential(`${entry.package} declares no credential`),
      moduleState: keptState,
      ...(fileStore !== undefined ? { fileStore } : {}),
      ...(options.fileLimits !== undefined ? { fileLimits: options.fileLimits } : {}),
    });
    pluginPlugins.set(key, instance);
    return instance;
  };

  // Outside any run: a module's calls here may read its state, never write it.
  const buildCatalog = (tenant: string, read: CatalogRead): Promise<CatalogSnapshot> => inCallOrigin({ kind: 'command' }, () => catalogOf(tenant, read));

  /** Each connection's description, by its key, and when it was fetched. */
  const described = new Map<string, { tenant: string; name: string; schema: Awaited<ReturnType<typeof introspectAdapter>>['schema']; fetchedAtMs: number }>();

  /** Whether `read` asks for the description of `tenant`'s connection `name` by age. */
  const asksAbout = (read: CatalogRead, name: string): boolean => read.uses === undefined || read.uses.has(name);

  type Description = Awaited<ReturnType<typeof introspectAdapter>>['schema'];
  type Described = { ok: true; schema: Description } | { ok: false; error: unknown };
  /** A describe under way, by connection key: everyone who asks while it is shares it, whatever they ask for. */
  const describing = new Map<string, Promise<Described>>();
  /** When each connection's last describe failed, by its key, until one succeeds. */
  const failedAt = new Map<string, number>();

  /** Whether `read` has the connection under `key` described again: never
   *  one it does not ask about, unless the host holds no description of it;
   *  else one older than its purpose allows, unless its last describe failed
   *  within that age or `describedAfterFailureSeconds`, whichever is less. */
  const dueAgain = (key: string, name: string, read: CatalogRead): boolean => {
    const kept = described.get(key);
    if (kept === undefined || (read.again === true && asksAbout(read, name))) return true;
    if (!asksAbout(read, name) || read.purpose === undefined) return false;
    const at = now().getTime();
    const within = describedWithinMs(read.purpose);
    if (at - kept.fetchedAtMs <= within) return false;
    const failed = failedAt.get(key);
    return failed === undefined || at - failed > Math.min(within, describedAfterFailureSeconds * 1000);
  };
  const describeShared = (tenant: string, connection: StoredConnection, { module, instance }: Loaded): Promise<Described> => {
    const key = connectionKey(tenant, connection.name);
    const going = describing.get(key);
    if (going !== undefined) return going;
    const started = (async (): Promise<Described> => {
      try {
        const { schema } = await introspectAdapter(instance.adapter, module.manifest);
        described.set(key, { tenant, name: connection.name, schema, fetchedAtMs: now().getTime() });
        failedAt.delete(key);
        describedVersions.set(tenant, describedVersionOf(tenant) + 1);
        return { ok: true, schema };
      } catch (error) {
        failedAt.set(key, now().getTime());
        return { ok: false, error };
      } finally {
        describing.delete(key);
      }
    })();
    describing.set(key, started);
    return started;
  };

  /** `connection`'s description, described again first when the one kept is
   *  older than `read` allows; one `read` does not ask about stays as it is,
   *  however old. A describe that fails keeps the one the host has: the
   *  caller goes on with it, and the next asks again. */
  const describedOf = async (tenant: string, connection: StoredConnection, read: CatalogRead) => {
    const loaded = await load(tenant, connection);
    const { module } = loaded;
    const key = connectionKey(tenant, connection.name);
    const kept = described.get(key);
    if (kept !== undefined && !dueAgain(key, connection.name, read)) return { module, schema: kept.schema };
    const answer = await describeShared(tenant, connection, loaded);
    if (answer.ok) return { module, schema: answer.schema };
    if (kept === undefined) throw answer.error;
    log.warn(`${shown(tenant)}'s connection "${shown(connection.name)}" could not be described again (${answer.error instanceof Error ? answer.error.message : String(answer.error)}): its last description stands, and the next use tries again`);
    return { module, schema: kept.schema };
  };

  const catalogOf = async (tenant: string, read: CatalogRead): Promise<CatalogSnapshot> => {
    const connections = await store.connections.list(tenant);
    const adapters = new Map<string, CatalogAdapterInput & { schemas: NonNullable<CatalogAdapterInput['schemas']> }>();
    for (const connection of connections) {
      const { module, schema } = await describedOf(tenant, connection, read);
      const installedFrom = packages.get(connection.adapterType);
      const entry = adapters.get(connection.adapterType) ?? { manifest: module.manifest, schemas: {}, ...(installedFrom !== undefined ? { package: installedFrom } : {}) };
      entry.schemas[connection.name] = schema;
      adapters.set(connection.adapterType, entry);
    }
    const units: CatalogAdapterInput[] = [];
    if (manualUnit !== undefined) units.push({ manifest: MANUAL_MANIFEST, schemas: { '': (await introspectAdapter(manualUnit, MANUAL_MANIFEST)).schema } });
    if (systemUnit !== undefined) units.push({ manifest: SYSTEM_MANIFEST, schemas: { '': (await introspectAdapter(systemUnit, SYSTEM_MANIFEST)).schema } });
    return buildCatalogSnapshot({
      adapters: [...units, ...adapters.values()],
      credentials: Object.fromEntries(
        connections.map(({ name, adapterType }) => {
          const declared = moduleOf(adapterType).credentials[0];
          return [name, { adapters: [adapterType], ...(declared !== undefined ? { credential: declared.name } : {}) }];
        }),
      ),
      plugins: catalogPlugins([...new Set([...pluginEntries.values()].map((entry) => pluginInstanceOf(tenant, entry).manifest))]),
    });
  };

  /** The tenant's catalog, each description `read` asks about no older than
   *  its purpose allows. The same descriptions give the same snapshot, so
   *  what is kept by snapshot (the checks' stamps) stays. */
  const catalogFor = async (tenant: string, read: CatalogRead): Promise<CatalogSnapshot> => {
    const kept = catalogs.get(tenant);
    const young = (): boolean => [...described.entries()].every(([key, one]) => one.tenant !== tenant || !dueAgain(key, one.name, read));
    if (kept !== undefined && kept.builtFrom === describedVersionOf(tenant) && young()) return kept.snapshot;
    const snapshot = await buildCatalog(tenant, read);
    const text = JSON.stringify(snapshot);
    const same = kept !== undefined && kept.text === text;
    catalogs.set(tenant, { snapshot: same ? kept.snapshot : snapshot, text, builtFrom: describedVersionOf(tenant) });
    return same ? kept.snapshot : snapshot;
  };

  const catalog = (tenant: string, read: { purpose?: CatalogPurpose } = {}): Promise<CatalogSnapshot> => catalogFor(tenant, read.purpose !== undefined ? { purpose: read.purpose } : {});

  /** The connections a run of `saved` uses, by the last check of its text
   *  this host kept: undefined (every one) when that check read every
   *  connected system, when the text does not check, or when no check of it
   *  is kept any longer. A check made only to learn them would be one the
   *  run's own then skips, on descriptions the run may not trust; the run's
   *  check notes them again. */
  const usesOf = (tenant: string, saved: SavedProgram): ReadonlySet<string> | undefined => uses.get(usesKey(tenant, saved));

  /** The connections a check of `saved` reads, learned by checking it on the
   *  descriptions the host holds (the check says which it read, as it does a
   *  run's): a save, and a check in the background of a text with no check
   *  kept, then describe only those again. Undefined when the check read
   *  every system, or the text does not check on what is held, so all are
   *  asked about. A system never described is described first, as any read
   *  of the catalog must. */
  const readsOf = async (tenant: string, saved: Pick<SavedProgram, 'source' | 'languageVersion'>): Promise<ReadonlySet<string> | undefined> => {
    const check = { source: saved.source, catalog: await catalogFor(tenant, {}), languageVersion: saved.languageVersion };
    try {
      if (keptChecks.answerOf(check) === undefined) return undefined;
    } catch (error) {
      if (error instanceof MovementEngineError) return undefined;
      throw error;
    }
    const systems = keptChecks.entryOf(check)?.systems;
    return systems === undefined ? undefined : new Set(systems.map(({ connection }) => connection));
  };

  /** The catalog for a run of `programs` (a delivery's listening programs,
   *  or a run's one): only the connections they use are described again
   *  when older than a run allows. */
  const catalogForRun = async (tenant: string, programs: readonly SavedProgram[]): Promise<CatalogSnapshot> => {
    const used = new Set<string>();
    for (const saved of programs) {
      const of = usesOf(tenant, saved);
      if (of === undefined) return catalogFor(tenant, { purpose: 'run' });
      for (const name of of) used.add(name);
    }
    return catalogFor(tenant, { purpose: 'run', uses: used });
  };

  /** Every description of `tenant`'s, or of its connection `name`, is
   *  fetched again on next use. */
  const forgetDescribed = (tenant: string, name?: string): void => {
    for (const [key, one] of [...described.entries()]) {
      if (one.tenant === tenant && (name === undefined || one.name === name)) {
        described.delete(key);
        failedAt.delete(key);
      }
    }
    catalogs.delete(tenant);
  };

  const forget = (tenant: string, name: string): void => {
    loaded.delete(connectionKey(tenant, name));
    warnedNoStateId.delete(connectionKey(tenant, name));
    forgetDescribed(tenant, name);
  };

  /** The instance a run resolves: the tenant's connection holding that
   *  credential, or, for a module that declares none, its one connection. */
  const resolve = async (tenant: string, adapterType: string, credentialsId: string | undefined) => {
    const unit = unitOf(adapterType);
    if (unit !== undefined) return unit;
    const ofType = (await store.connections.list(tenant)).filter((c) => c.adapterType === adapterType);
    const connection =
      credentialsId !== undefined ? ofType.find((c) => c.credentialRef === credentialsId) : ofType.length === 1 && ofType[0].credentialRef === undefined ? ofType[0] : undefined;
    if (connection === undefined) throw new Error(`tenant ${tenant} has no "${adapterType}" connection${credentialsId !== undefined ? ` holding ${credentialsId}` : ' without a credential'}`);
    return (await load(tenant, connection)).instance.adapter;
  };

  /** The host one run's segments run against: its tenant's connections, and
   *  the run's own parks and waits (fenced by the lease a resume holds; a
   *  resumed leaf's notes kept with the segment's progress past it). */
  const hostFor = (run: EmbeddedRun, resume?: { fence: string; leaf?: string }): EngineHost => {
    const parks = runParkHost(runHost, {
      runId: run.runId,
      teamId: run.tenant,
      ...(resume !== undefined ? { fence: resume.fence } : {}),
      ...(resume?.leaf !== undefined ? { resumed: resume.leaf } : {}),
      // The park's own write marks the run parked (`parks.commit`).
      records: { ensureRun: async () => {}, markParked: async () => {} },
    });
    // Every call a run makes, to an adapter or a plugin, is made inside the run, so it is lent what a run's call is.
    const inRun = <T>(call: () => T): T => inCallOrigin({ kind: 'run', runId: run.runId }, call);
    return inProcessHost({
      ...options.engine,
      llm: {
        ...filled.llm,
        ...(pluginEntries.size > 0
          ? { transforms: pluginInvoker({ table: pluginEntries, tenant: run.tenant, instanceOf: (entry) => pluginInstanceOf(run.tenant, entry), fileStore, fileLimits: options.fileLimits, around: inRun }) }
          : {}),
      },
      adapters: {
        resolve: ({ adapterType, credentialsId }) => resolve(run.tenant, adapterType, credentialsId),
        around: (_segmentId, call) => inRun(call),
      },
      // A run reaches only its own tenant's connections.
      credentials: {
        belongsTo: async ({ credentialsId }) => (await store.connections.list(run.tenant)).some((c) => c.credentialRef === credentialsId),
      },
      clock: { now: async () => ({ nowIso: now().toISOString() }) },
      control: controlFor(run.runId),
      park: {
        sink: parks.sink,
        waits: parks.waits,
        wake: parks.wake,
        sources: parkSources(store.runHost.sources, run.tenant),
      },
    });
  };

  /** The run's total after a segment that spent what `result` says. */
  const spentBy = (run: EmbeddedRun, result: Pick<MovementRunResult, 'runSpentMicrodollars' | 'spentMicrodollars'>): number =>
    result.runSpentMicrodollars ?? run.spentMicrodollars + (result.spentMicrodollars ?? 0);

  const outcomeOf = (run: EmbeddedRun, result: MovementRunResult): EmbeddedRunOutcome => {
    run.spentMicrodollars = spentBy(run, result);
    return {
      ...namesOf(run),
      outcome: {
        ok: true,
        writes: result.writes,
        spentMicrodollars: run.spentMicrodollars,
        parked: result.parked === true,
        ...('returned' in result ? { returned: result.returned } : {}),
        ...(result.returnedUnwritable !== undefined ? { returnedUnwritable: result.returnedUnwritable } : {}),
      },
    };
  };

  /** A segment its run's cancel stopped: failed as `listen-fire cancel` leaves a run, with what it spent. */
  const cancelledOf = (run: EmbeddedRun, result: MovementRunResult): EmbeddedRunOutcome => {
    run.spentMicrodollars = spentBy(run, result);
    return { ...namesOf(run), outcome: { ok: false, error: CANCELLED_BY_OPERATOR } };
  };

  /** A segment that failed: the run keeps what it spent before it failed, as listen-fire's run row keeps it. */
  const failureOf = (run: EmbeddedRun, error: unknown): EmbeddedRunOutcome => {
    if (error instanceof MovementRunFailed) run.spentMicrodollars = spentBy(run, error.partial);
    return { ...namesOf(run), outcome: { ok: false, error: messageOf(error) } };
  };

  /** Each saved program as a delivery reads it, by its content: read once,
   *  not per delivery or arrival. */
  const readings = new Map<string, ReadProgram>();
  const readingOf = (saved: SavedProgram): { key: string; reading: ReadProgram } => {
    const key = contentKeyOf(saved);
    let reading = readings.get(key);
    if (reading === undefined) {
      reading = readProgram(saved);
      // A program saved again leaves its old reading behind: the oldest go.
      if (readings.size >= READINGS_KEPT) readings.delete(readings.keys().next().value ?? '');
      readings.set(key, reading);
    }
    return { key, reading };
  };

  /** The check's stamps of each program against one catalog of its tenant's,
   *  by the program's content; null for one that no longer checks. */
  const stampsByCatalog = new WeakMap<CatalogSnapshot, Map<string, Stamps | null>>();
  const stampsOf = async (tenant: string, saved: SavedProgram, key: string): Promise<Stamps | null> => {
    const snapshot = await catalogForRun(tenant, [saved]);
    let known = stampsByCatalog.get(snapshot);
    if (known === undefined) {
      known = new Map();
      stampsByCatalog.set(snapshot, known);
    }
    const kept = known.get(key);
    if (kept !== undefined) return kept;
    let stamps: Stamps | null = null;
    try {
      stamps = checkAnswerInRust({ source: saved.source, catalog: snapshot, languageVersion: saved.languageVersion }).stamps;
    } catch (error) {
      // A program that no longer checks opens no wait here: its run fails at
      // its own check, and says so in its outcome.
      if (!(error instanceof MovementEngineError)) throw error;
    }
    known.set(key, stamps);
    return stamps;
  };

  /** The instance that names the keys a module's records are waited on
   *  under: the connection `name`, else any of the module's. `awaitKeys`
   *  reads only the heads it is handed, so any of them answers alike. */
  const keyingInstance = async (tenant: string, adapterType: string, name: string | undefined): Promise<Adapter | undefined> => {
    const unit = unitOf(adapterType);
    if (unit !== undefined) return unit;
    const ofType = (await store.connections.list(tenant)).filter((c) => c.adapterType === adapterType);
    const connection = ofType.find((c) => c.name === name) ?? ofType[0];
    return connection === undefined ? undefined : (await load(tenant, connection)).instance.adapter;
  };

  /** The waits a delivery opens for the runs it starts, as listen-fire's door
   *  opens them (crates/lf/src/doors.rs `mint_runs`), on the records each run
   *  is handed: its trigger, on each edge its fired function awaits off its
   *  parameter, and each record the trigger's arrival carries (its
   *  `parents`), on each edge the function awaits off that record's type.
   *  The run reached them at delivery, so what lands on them from the
   *  delivery on counts. Each is keyed by the module's `awaitKeys`, asked
   *  once per edge and connection for every record on it. A wait on the
   *  trigger's own edge and record has the trigger noted on it, so the run is
   *  never answered by the arrival that started it. Each is live while the
   *  run's `fire_event` row is queued. */
  const deliveryWaitsOf = async (tenant: string, delivery: Delivery, minted: readonly MintedRun[]): Promise<DeliveryWait[]> => {
    // Each record a wait is owed on, by where the delivery handed it.
    const heads = new Map<string, AwaitHead>();
    const owed: Array<{ run: MintedRun; edge: string; connection: string | undefined; head: string }> = [];
    const adapter = (await catalogForRun(tenant, minted.map(({ saved }) => saved))).adapters[delivery.adapterType];
    for (const run of minted) {
      const stamps = await stampsOf(tenant, run.saved, run.key);
      if (stamps === null) continue;
      const connection = run.listen.credentialName ?? delivery.connection;
      const awaits = triggerAwaitsOf({ program: run.program, stamps, plan: run.listen.plan });
      const schema = listenSchemaOf(adapter, run.listen);
      // What a carried record owes is filed by its type's key; a stamp two
      // types show never got here, the judgement above left it undecided.
      const owedOff = (stamp: string | undefined): readonly string[] => {
        if (stamp === undefined) return [];
        const read = readStamp(schema, stamp);
        return ('key' in read ? awaits.carried[read.key] : undefined) ?? [];
      };
      const handed: Array<[string, AwaitHead | undefined, readonly string[]]> = [
        [`${run.index}`, headOf(run.arrival.landing), awaits.own],
        ...(run.arrival.parents ?? []).map((parent, place): [string, AwaitHead | undefined, readonly string[]] => [`${run.index}:${place}`, headOf(parent), owedOff(parent?.recordType)]),
      ];
      for (const [at, head, edges] of handed) {
        if (head === undefined) continue;
        heads.set(at, head);
        for (const edge of edges) owed.push({ run, edge, connection, head: at });
      }
    }
    // One `awaitKeys` per edge and connection, its heads each record once.
    const askedOf = (connection: string | undefined, edge: string) => JSON.stringify([connection ?? null, edge]);
    type Asked = { connection: string | undefined; edge: string; on: string[]; keys: Map<string, string | null> };
    const asked = new Map<string, Asked>();
    for (const { edge, connection, head } of owed) {
      const group: Asked = asked.get(askedOf(connection, edge)) ?? { connection, edge, on: [], keys: new Map() };
      if (!group.on.includes(head)) group.on.push(head);
      asked.set(askedOf(connection, edge), group);
    }
    for (const { connection, edge, on, keys } of asked.values()) {
      const keying = (await keyingInstance(tenant, delivery.adapterType, connection))?.arrivals;
      // A module that offers no `awaitKeys` opens no wait here.
      if (keying === undefined) continue;
      const answered = await keying.awaitKeys({ edge, heads: on.flatMap((head) => heads.get(head) ?? []) });
      if (answered.length !== on.length) throw new Error(`${delivery.adapterType}: awaitKeys answered ${answered.length} keys for ${on.length} heads`);
      on.forEach((head, i) => keys.set(head, 'gone' in answered[i] ? null : answered[i].key));
    }
    const waits: DeliveryWait[] = [];
    for (const { run, edge, connection, head } of owed) {
      const key = asked.get(askedOf(connection, edge))?.keys.get(head);
      if (key === undefined) continue;
      // Two records may be handed on one edge and key: the run has one wait there.
      if (waits.some((w) => w.runId === run.runId && w.edge === edge && w.key === key)) continue;
      const { arrival } = run;
      const own = key !== null && edge === arrival.edge && key === arrival.key;
      waits.push({ runId: run.runId, edge, key, fireKey: fireKeyOf(run.runId), ...(own ? { preNoted: { identity: arrival.identity, version: arrival.version ?? null } } : {}) });
    }
    return waits;
  };

  /** The listen a queued run runs, as its tenant's programs hold it now:
   *  null once its program is gone, no longer reads, or no longer holds that
   *  listen as it was when the delivery judged the arrival. */
  const queuedListen = async (fire: FireRow): Promise<{ saved: SavedProgram; listen: PlannedListen } | null> => {
    const saved = (await store.programs.list(fire.tenant)).find((program) => program.name === fire.program);
    if (saved === undefined) return null;
    const { reading } = readingOf(saved);
    const listen = reading.readable ? reading.listens.find((one) => one.pipeline === fire.pipeline && one.refused === undefined) : undefined;
    return listen === undefined ? null : { saved, listen };
  };

  /** The run a delivery queued as its `fire_event` row `fire`, started from
   *  the mark before the delivery's arrivals, under its receipt: the
   *  receipt and the run row are one write, then the run's record; null,
   *  and nothing run, when its listen has run the arrival before. A retry of
   *  the row whose own run took the receipt starts it only when its record
   *  was never kept (its process died between the two writes): any other
   *  is in hand already. Throws, its row left for a later `tick`, when a
   *  write fails. */
  const startQueued = async (fire: FireRow, asked: { readsReturned: boolean; seed?: number }): Promise<EmbeddedRunOutcome | null> => {
    const { tenant, runId, arrival } = fire;
    const found = await queuedListen(fire);
    if (found === null) {
      if ((await statusOf(runId)) === null) {
        log.warn(`${fire.program}: the listen that took the arrival ${arrival.identity} on ${arrival.edge} changed before its run started: it runs nothing`);
        await store.runHost.leases.dropRunState({ runId });
      }
      return null;
    }
    const { saved: program, listen } = found;
    const connections = await store.connections.list(tenant);
    const firedAt = now();
    const firedAtIso = firedAt.toISOString();
    const seed = asked.seed ?? freshSeed();
    const triggerEvent = arrivalTriggerOf({ pipelineInputId: listen.pipeline, adapterType: listen.plan.adapter, arrival, now: firedAt });
    const { costCapMicrodollars, maxSegmentSeconds, ...segmentLimits } = limits;
    const run: EmbeddedRun = {
      runId,
      tenant,
      program: program.name,
      movement: listen.plan.movement,
      input: {
        source: program.source,
        languageVersion: program.languageVersion,
        movementName: listen.plan.movement,
        event: triggerEvent,
        firedAt: firedAtIso,
        seed,
        teamId: tenantIdOf(tenant),
        catalog: await catalogForRun(tenant, [program]),
        credentialIds: Object.fromEntries(connections.flatMap(({ name, credentialRef }) => (credentialRef !== undefined ? [[name, credentialRef]] : []))),
        limits: segmentLimits,
        triggerMark: fire.arrivalMark,
        ...(costCapMicrodollars !== undefined ? { costCapMicrodollars } : {}),
        ...(maxSegmentSeconds !== undefined ? { maxSegmentSeconds } : {}),
      },
      spentMicrodollars: 0,
    };
    // The run's facts as listen-fire's run row keeps them: what it fired with.
    const facts = { source: program.source, languageVersion: program.languageVersion, event: triggerEvent, movementName: listen.plan.movement, firedAt: firedAtIso, seed, triggerMark: fire.arrivalMark };
    const started = await store.runHost.startArrivalRun({
      teamId: tenant,
      listen: listen.pipeline,
      key: fire.receipt,
      runId,
      file: program.name,
      movement: listen.plan.movement,
      startedAt: firedAtIso,
      input: JSON.stringify(facts),
      deliveryId: fire.deliveryId,
    });
    if (!started) {
      if ((await statusOf(runId)) === null) {
        log.warn(`${program.name}:${listen.plan.movement} has run the arrival ${arrival.identity} on ${arrival.edge} before: this delivery runs nothing`);
        // The waits the delivery opened for a run that never starts go.
        await store.runHost.leases.dropRunState({ runId });
        return null;
      }
      if ((await store.runs.get(runId)) !== null) return null;
    }
    await store.runs.put(run);
    let outcome: EmbeddedRunOutcome;
    let parked = false;
    try {
      // Asked on this call only, never kept on the run's record: a later step reads that record.
      const result = await marks.holding(store.runHost, () =>
        inSegment(run.runId, () => runMovement({ ...run.input, runId: run.runId, host: hostFor(run), keptChecks, ...askedEvery, ...(asked.readsReturned ? { readsReturned: true } : {}) })),
      );
      parked = result.parked === true;
      outcome = result.cancelled === true ? cancelledOf(run, result) : outcomeOf(run, result);
    } catch (error) {
      outcome = failureOf(run, error);
    }
    // A check the run made afresh may read other systems than the last: the next run describes those.
    const checked = keptChecks.entryOf(checkInputOf(run.input));
    if (checked !== undefined) noteUses(tenant, program, checked);
    await store.runs.put(run);
    // A run that parked was marked so by its park's write.
    if (!parked) await settleRun(run, settled(outcome.outcome.ok ? 'completed' : 'failed', outcome.outcome));
    // Its live state after the segment, as listen-fire leaves it: a failed
    // run's torn down, and a quiescent one's (the waits its delivery opened
    // on a branch it never took) gone, or they would keep every later
    // arrival on those records from the sweep while the run is kept.
    if (outcome.outcome.ok) await clearIfQuiescent(store.runHost, { runId: run.runId });
    else await abandonRun(runHost, { runId: run.runId });
    return outcome;
  };

  /**
   * One delivery from `source`, to the listens of `programs`, as
   * listen-fire's door takes it. Each arrival is judged against every listen
   * on its edge (`listenFires`), and a run minted for each it fires, in the
   * order the arrivals came. Then one write keeps the delivery: its arrivals
   * logged, a `fire_event` row per minted run, and the waits its runs open
   * on their triggers, from the mark before them, each live while its run's
   * row is queued. Each row is then run here (`startQueued`) and done; one
   * that fails stays, due a run lease after the delivery, for `tick` to
   * start, and the delivery's provider id is forgotten so its sender's
   * retry is kept again (listen-fire's door answers 500 there). Then the runs
   * the arrivals woke step on. What runs nothing is said
   * once per delivery: an undecided verdict; an arrival that fits no node
   * the listens on its edge state; a listen this host does not fire as
   * written; a program it cannot read. A step's mark is held throughout, so
   * a tick's sweep forgets none of the delivery's arrivals before its runs'
   * waits read them.
   */
  const deliver = (tenant: string, input: Delivering): Promise<DispatchOutcome> =>
    // Judging an arrival lends a module no state; each run it starts is its own origin (`hostFor`).
    inCallOrigin({ kind: 'arrival' }, () => delivering(tenant, input));

  /** `readsReturned`: the runs the delivery starts hand back what their
   *  functions returned; never the runs it wakes. `seed`: the one each run
   *  it starts draws from; a run a later `tick` starts gets a fresh one. */
  type Delivering = { programs: readonly SavedProgram[]; delivery: Delivery; source: DeliverySource; readsReturned: boolean; seed?: number };

  const delivering = (tenant: string, input: Delivering): Promise<DispatchOutcome> => {
    const { programs, delivery, source, readsReturned, seed } = input;
    return marks.holding(store.runHost, async () => {
      const at = now();
      const lines: string[] = [];
      const say = (line: string): void => {
        if (!lines.includes(line)) lines.push(line);
      };
      const reading: Array<{ saved: SavedProgram; key: string; read: ReadableProgram }> = [];
      for (const saved of programs) {
        const { key, reading: read } = readingOf(saved);
        if (read.readable) reading.push({ saved, key, read });
        else say(read.why);
      }
      for (const { saved, read } of reading) {
        for (const listener of read.settings) if (listener.adapter === delivery.adapterType) say(settingsLine(saved.name, listener));
      }
      const delivered = { adapterType: delivery.adapterType, ...(delivery.connection !== undefined ? { credentialName: delivery.connection } : {}) };
      const nowMs = at.getTime();
      // A listen reads an arrival's fields by the names its program writes,
      // which its connection's schema maps from the ids its module keys them by.
      // Only the systems of the programs that listen for it are described again.
      const listening = reading.filter(({ read }) => read.listens.some((listen) => listen.plan.adapter === delivery.adapterType)).map(({ saved }) => saved);
      const adapter = (await catalogForRun(tenant, listening)).adapters[delivery.adapterType];
      const minted: MintedRun[] = [];
      const unjudged: Array<Omit<ArrivalNotJudged, 'deliveryId'>> = [];
      for (const [index, arrival] of delivery.arrivals.entries()) {
        if ('gone' in arrival) continue;
        // Whether a listen on the edge took it (an undecided one counts), and
        // what was said of the listens it does not fit.
        let taken = false;
        const misfitLines: string[] = [];
        for (const { saved, key, read } of reading) {
          for (const listen of read.listens) {
            const schema = listenSchemaOf(adapter, listen);
            const verdict = listenFires(listen, arrival, { ...delivered, ...(schema !== undefined ? { schema } : {}) }, nowMs);
            if (verdict === null) continue;
            const named = `${saved.name}:${listen.plan.movement}`;
            if (listen.refused !== undefined) {
              taken = true;
              say(`${named}: ${listen.refused}: it runs nothing`);
              continue;
            }
            if ('skips' in verdict) continue;
            // This host asks no host function, so a listen whose filter
            // calls one keeps the arrival unjudged, as an undecided one.
            const undecided = 'undecided' in verdict ? verdict.undecided : 'asks' in verdict ? `this listen's filter calls ${verdict.asks.map((question) => question.plugin).join(', ')}, a host function, and this host answers none` : undefined;
            if (undecided !== undefined) {
              taken = true;
              say(`${named}: an arrival on ${arrival.edge} cannot be judged (${undecided}): it runs nothing`);
              unjudged.push({
                program: saved.name,
                movement: listen.plan.movement,
                pipeline: listen.pipeline,
                arrival: arrivalReceiptKey(arrival),
                edge: arrival.edge,
                adapterType: delivery.adapterType,
                identity: arrival.identity,
                ...(arrival.landing.recordId !== undefined ? { recordId: arrival.landing.recordId } : {}),
                landing: arrival.landing,
                reason: undecided,
              });
              continue;
            }
            if (listen.landing !== undefined) {
              if ('unread' in listen.landing) {
                taken = true;
                say(`${named}: an arrival on ${arrival.edge} cannot be checked against the node its listen states (${listen.landing.unread}): it runs nothing`);
                continue;
              }
              // The verdict above already refused a stamp two types show.
              const heard = arrivalAsRead(listen.plan, arrival, schema);
              const fit = landingMisfits({ ...listen.landing, landing: ('read' in heard ? heard.read : arrival).landing.fields });
              if (fit.misfits.length > 0) {
                misfitLines.push(`${named}: the arrival ${arrival.identity} on ${arrival.edge} is not a ${fit.node} (${fit.misfits.join('; ')}): it runs nothing`);
                continue;
              }
            }
            taken = true;
            minted.push({ saved, key, program: read.program, listen, arrival, index, runId: randomUUID(), receipt: arrivalReceiptKey(arrival) });
          }
        }
        // listen-fire says these at debug when another listen took the
        // arrival; this host's log has no debug.
        if (!taken) for (const line of misfitLines) say(line);
      }

      const receipt = randomUUID();
      const waits = await deliveryWaitsOf(tenant, delivery, minted);
      // The rows this call runs itself: a drain takes one only once the call
      // has had a run lease to, so only one that failed or whose process died.
      const dueAt = new Date(at.getTime() + RUN_LEASE_TTL_MS).toISOString();
      const fires = minted.map((run): Omit<FireRow, 'arrivalMark'> => ({
        tenant,
        program: run.saved.name,
        pipeline: run.listen.pipeline,
        arrival: run.arrival,
        runId: run.runId,
        receipt: run.receipt,
        deliveryId: receipt,
      }));
      const resendSeconds = modules.get(delivery.adapterType)?.manifest.resendWindowSeconds;
      const kept = await store.runHost.keepDelivery({
        subscriptionId: JSON.stringify([tenant, delivery.adapterType, delivery.connection ?? null]),
        delivery: { id: receipt, externalId: delivery.id ?? null, receivedAt: at.toISOString(), source, inline: true, events: [] },
        work: fires.map((fire): NewWorkRow => ({ kind: FIRE_EVENT_WORK_KIND, key: fireKeyOf(fire.runId), payload: fire, dueAt, teamId: tenant })),
        arrivals: {
          teamId: tenant,
          adapterType: delivery.adapterType,
          arrivals: newArrivalsOf(delivery.arrivals),
          at: at.toISOString(),
          resendWindowMs: resendSeconds !== undefined ? resendSeconds * 1000 : DEFAULT_RESEND_WINDOW_MS,
        },
        waits,
      });
      if (!kept.kept) {
        log.warn(`delivery ${delivery.id ?? receipt} was kept before: it runs nothing`);
        return { runs: [], notJudged: [] };
      }
      const notJudged = unjudged.map((fact) => ({ ...fact, deliveryId: receipt }));
      for (const line of lines) log.warn(line);
      const outcomes: EmbeddedRunOutcome[] = [];
      const failures: string[] = [];
      for (const fire of fires) {
        const key = fireKeyOf(fire.runId);
        try {
          const outcome = await startQueued({ ...fire, arrivalMark: kept.arrivalMark }, { readsReturned, ...(seed !== undefined ? { seed } : {}) });
          if (outcome !== null) outcomes.push(outcome);
        } catch (error) {
          failures.push(`${fire.program}, the arrival ${fire.arrival.identity} on ${fire.arrival.edge}: ${messageOf(error)}`);
          continue;
        }
        // A row left undone is run again by a tick, which starts nothing twice.
        await store.runHost.completeKey({ key }).catch((error: unknown) => log.warn(`the row of run ${fire.runId} was not completed (${messageOf(error)}): a tick runs it again, and it starts nothing twice`));
      }
      outcomes.push(...(await stepWork({ dueBy: now().toISOString(), kinds: [WAKE_AWAIT_WORK_KIND], tenant })));
      if (failures.length === 0) return { runs: outcomes, notJudged };
      const failed = `${failures.length} run(s) of the delivery did not start: ${failures.join('; ')}: \`tick\` starts each once a run lease has passed`;
      // The sender's retry under the same id is kept, not taken for this one.
      if (delivery.id !== undefined) {
        await store.runHost.forgetDeliveryId({ id: receipt }).catch((error: unknown) => {
          throw new Error(`${failed}; its delivery id was not forgotten: ${messageOf(error)}`);
        });
      }
      throw new Error(failed);
    });
  };

  /**
   * A delivery this host cannot route is refused, never dropped without a
   * word: one from a module it does not have, or for a connection the tenant
   * does not hold (none of the module's, when it names none); an arrival
   * that does not parse; and one naming no `key` on an edge that is no root
   * of the module's schema, which no wait on the record it landed on would
   * ever hear.
   */
  const refuseMisaddressed = async (tenant: string, delivery: Delivery): Promise<void> => {
    const { adapterType } = delivery;
    // A unit is in every tenant's scope with no connection: its delivery needs none, and names none.
    const unit = unitOf(adapterType);
    if (unit === undefined) {
      moduleOf(adapterType);
      const held = (await store.connections.list(tenant)).filter((connection) => connection.adapterType === adapterType);
      if (delivery.connection !== undefined && !held.some((connection) => connection.name === delivery.connection)) {
        throw new Error(`tenant ${tenant} has no "${adapterType}" connection named "${delivery.connection}": its delivery runs nothing`);
      }
      if (held.length === 0) throw new Error(`tenant ${tenant} has no "${adapterType}" connection: its delivery runs nothing`);
    } else if (delivery.connection !== undefined) {
      throw new Error(`"${adapterType}" is a unit every tenant has, with no connection: its delivery names "${delivery.connection}" and runs nothing`);
    }
    // The descriptions as the host has them: routing a delivery describes no system again.
    const schemas = (await catalogFor(tenant, { purpose: 'run', uses: new Set() })).adapters[adapterType]?.schemas ?? {};
    const reached = delivery.connection !== undefined ? [schemas[delivery.connection]] : Object.values(schemas);
    const roots = new Set(reached.flatMap((schema) => Object.keys(schema?.collections ?? {})));
    for (const [index, arrival] of delivery.arrivals.entries()) {
      const parsed = WireArrival.safeParse(arrival);
      if (!parsed.success) {
        throw new Error(`arrival ${index} of the "${adapterType}" delivery is not an arrival (${parsed.error.issues.map((issue) => `${issue.path.join('.') || 'it'}: ${issue.message}`).join('; ')}): its delivery runs nothing`);
      }
      if (!('gone' in arrival) && arrival.key === undefined && !roots.has(arrival.edge)) {
        throw new Error(
          `arrival ${index} on ${arrival.edge} names no key, and ${arrival.edge} is no root edge of "${adapterType}": a wait on the record it landed on would never hear it; name that record (\`key\`)`,
        );
      }
    }
  };

  /** One parked run's step: a segment re-entered from its leaf (or a race
   *  settled), its cost counted on from what the run spent before. A step
   *  that ends its run answers the run's settle, which the drain writes in
   *  the step's end, under the lease: a lease lost there writes neither,
   *  leaving the leaf parked for the run's next holder. A step that fails
   *  records the failure itself, and the drain tears the run down. */
  const stepperFor = (run: EmbeddedRun, fence: string, stepped: EmbeddedRunOutcome[]): StepLeaf => {
    return async (request, settle) => {
      const host = hostFor(run, { fence, ...(request.kind === 'leaf' ? { leaf: request.address } : {}) });
      const input = { ...run.input, runId: run.runId, priorSpentMicrodollars: run.spentMicrodollars, state: request.state, host, ...askedEvery };
      // The wake is handed the cached answer of its text's check on the
      // catalog the run started with: the engine checks only if it misses.
      const checkCache = keptChecks.slotFor(checkInputOf(run.input));
      try {
        const result = await marks.holding(store.runHost, () =>
          inSegment(run.runId, () =>
            request.kind === 'leaf'
              ? resumeMovement({ ...input, checkCache, ...(request.reenter ? { reenter: true } : {}), deferRaceSettlement: request.deferRaceSettlement })
              : settleRaceFrame({ ...input, frameAddress: request.frameAddress }),
          ),
        );
        if (result.cancelled === true) {
          stepped.push(cancelledOf(run, result));
          await store.runs.put(run);
          // The drain ends the run, as a cancel of a waiting run ends it.
          return { kind: 'cancelled' };
        }
        const outcome = outcomeOf(run, result);
        stepped.push(outcome);
        await store.runs.put(run);
        const deferredRaceFrames = result.deferredRaceFrames ?? [];
        if (result.parked === true) return { kind: 'parked', parkedAddress: result.parkedAddress, deferredRaceFrames };
        // A race the segment left its run to settle is owed: the run goes on.
        const endsRun = deferredRaceFrames.length === 0 && (await settle.runComplete());
        return { kind: 'completed', deferredRaceFrames, ...(endsRun ? { settle: settled('completed', outcome.outcome) } : {}) };
      } catch (error) {
        const message = messageOf(error);
        const failure = failureOf(run, error);
        stepped.push(failure);
        await store.runs.put(run);
        await settleRun(run, settled('failed', failure.outcome));
        return { kind: 'failed', error: message };
      }
    };
  };

  /** The run's step under `lease`, the run read again under it, only while
   *  it is parked, as listen-fire's parked stepper. One that ended (completed
   *  or failed since its row was queued, or no longer kept) steps nothing.
   *  One still `running` is busy, its row retried; no row should name one,
   *  since a park marks its run parked in its own write. */
  const parkedStepper = async (runId: string, lease: HeldRunLease, stepped: EmbeddedRunOutcome[]): Promise<StepLeaf | 'busy' | 'ended'> => {
    const run = await store.runs.get(runId);
    const status = await statusOf(runId);
    if (run === null || status === null) return 'ended';
    switch (status) {
      case 'parked':
        return stepperFor(run, lease.token, stepped);
      case 'running':
        return 'busy';
      case 'completed':
      case 'failed':
        return 'ended';
      default: {
        const unreachable: never = status;
        throw new Error(`unhandled run status ${JSON.stringify(unreachable)}`);
      }
    }
  };

  /** The run a claimed row steps, by its kind: a delivery's row names the
   *  run it starts, a wake names its wait, a timer's or a race's row names
   *  only its run. Null for a run the host no longer keeps. */
  const rowRun = async (claimed: ClaimedWork): Promise<DueRow | null> => {
    if (claimed.kind === FIRE_EVENT_WORK_KIND) {
      return { kind: FIRE_EVENT_WORK_KIND, fire: fireRowOf(claimed.payload) ?? fail(`a ${claimed.kind} row whose payload names no run: ${JSON.stringify(claimed.payload)}`) };
    }
    const kind = runHostWorkKindOf(claimed.kind) ?? fail(`claimed a work row of kind ${claimed.kind}, which this host never queues`);
    if (kind === WAKE_AWAIT_WORK_KIND) {
      const wake = waitWakeOf(claimed.payload) ?? fail(`a ${kind} row whose payload names no wait: ${JSON.stringify(claimed.payload)}`);
      const run = await store.runs.get(wake.runId);
      return run === null ? null : { kind, run, wake };
    }
    const runId: unknown = Reflect.get(Object(claimed.payload), 'runId');
    if (typeof runId !== 'string') fail(`a ${kind} row whose payload names no run: ${JSON.stringify(claimed.payload)}`);
    const run = await store.runs.get(runId);
    return run === null ? null : { kind, run };
  };

  /** One claimed row's run, stepped under its lease if it is still parked:
   *  a timer's due leaves, the await a wake names, or the races the run owes.
   *  Busy when another process holds the run, or took it over while its
   *  drain ran (the lease lost: the leaf claimed goes back to parked, and
   *  only this row's retry steps it on), or the run is not yet marked
   *  parked. */
  const stepRow = async (row: DueRow, dueBy: string, stepped: EmbeddedRunOutcome[]): Promise<'done' | 'busy'> => {
    if (row.kind === FIRE_EVENT_WORK_KIND) {
      // A row a tick starts has no caller waiting on what its function returned.
      const outcome = await startQueued(row.fire, { readsReturned: false });
      if (outcome !== null) stepped.push(outcome);
      return 'done';
    }
    const { runId, tenant: teamId } = row.run;
    const leases = store.runHost.leases;
    switch (row.kind) {
      case WAKE_AWAIT_WORK_KIND: {
        let runBusy = false;
        const { busy } = await wakeWait(runHost, {
          wake: row.wake,
          teamId,
          stepper: async ({ lease }) => {
            const step = await parkedStepper(runId, lease, stepped);
            runBusy = step === 'busy';
            return typeof step === 'string' ? null : step;
          },
        });
        return busy || runBusy ? 'busy' : 'done';
      }
      case RESUME_TIMER_WORK_KIND: {
        const held = await withRunLease(leases, runId, async (lease) => {
          const step = await parkedStepper(runId, lease, stepped);
          return typeof step === 'string' ? step : drainDueTimers(runHost, { runId, teamId, dueBy, lease, step });
        });
        if (held.kind === 'busy') return 'busy';
        switch (held.value) {
          case 'busy':
          case 'leaseLost':
            return 'busy';
          // A run that ended has nothing to wake: a timer leaf it left behind
          // is never armed again.
          case 'ended':
            return 'done';
          case 'done': {
            // The run's one timer row, re-armed while it is claimed, outlives
            // the completion that follows, due at the run's next timer.
            const next = await nextTimerWake(runHost, { runId });
            if (next !== null) await armTimerWake(store.runHost, { runId, teamId, wakeAt: next });
            return 'done';
          }
          default: {
            const unreachable: never = held.value;
            throw new Error(`unhandled timer drain ${JSON.stringify(unreachable)}`);
          }
        }
      }
      case SETTLE_RACE_WORK_KIND: {
        // A race an arm won and left its run to settle, its drain died
        // before it did: the run's races are settled, and nothing else.
        const held = await withRunLease(leases, runId, async (lease) => {
          const step = await parkedStepper(runId, lease, stepped);
          return typeof step === 'string' ? step : drainOwedRaces(runHost, { runId, teamId, lease, step });
        });
        if (held.kind === 'busy') return 'busy';
        return held.value === 'busy' || held.value === 'leaseLost' ? 'busy' : 'done';
      }
      default: {
        const unreachable: never = row;
        throw new Error(`unhandled work row ${JSON.stringify(unreachable)}`);
      }
    }
  };

  /** Every due row of `kinds` (absent: the run host's and the runs a
   *  delivery queued) stepped once; given `tenant`, only that tenant's runs' rows (claimed by its team
   *  where the store keeps rows' teams; any other tenant's row claimed is
   *  left due for a later step). A row that throws stays leased, retried once
   *  its lease lapses; the rows claimed after it go back due at once. */
  const stepWork = async (input: { dueBy: string; kinds?: readonly EmbeddedWorkKind[]; tenant?: string }): Promise<EmbeddedRunOutcome[]> => {
    const work = store.runHost.work;
    const stepped: EmbeddedRunOutcome[] = [];
    const claims = await work.claimDue({
      limit: 100,
      leaseMs: RUN_LEASE_TTL_MS,
      dueBy: input.dueBy,
      kinds: input.kinds ?? [...RUN_HOST_WORK_KINDS, FIRE_EVENT_WORK_KIND],
      ...(input.tenant !== undefined ? { teamId: input.tenant } : {}),
    });
    for (const [index, claimed] of claims.entries()) {
      try {
        const row = await rowRun(claimed);
        // A run the host no longer keeps has nothing to step.
        if (row === null) await work.complete(claimed);
        else if (input.tenant !== undefined && tenantOf(row) !== input.tenant) await work.release({ ...claimed, why: 'busy' });
        // Another process holds the run: its row goes back for later.
        else if ((await stepRow(row, input.dueBy, stepped)) === 'busy') await work.release({ ...claimed, why: 'busy' });
        else await work.complete(claimed);
      } catch (error) {
        // Never stepped, so no attempt of theirs (`busy`). Best effort: a
        // release that fails leaves its row leased until its lease lapses,
        // and the error thrown is still the one that stopped the step.
        for (const unstepped of claims.slice(index + 1)) await work.release({ ...unstepped, why: 'busy' }).catch(() => {});
        throw error;
      }
    }
    return stepped;
  };

  /** The state id kept in the credential stored at `ref`; absent or empty is none. */
  const storedStateId = async (ref: string): Promise<string | undefined> => {
    const record = await vault.resolve(ref);
    return record === null ? undefined : stateIdIn(record.fields);
  };

  /** The credential `connect` stores at `ref`, and the state id it leaves
   *  behind when its id is not kept. The host makes the id, for every module
   *  (one that keeps no state today may later). A new OAuth sign in is a new
   *  account, so it gets a new id. A static credential keeps the id stored at
   *  its ref only while a live connection of that name holds the ref and is a
   *  connection of this same module: a vault record outlives its connection,
   *  and its id may then have values written under it that no delete has
   *  seen; and a different module's connection would hand them to the next
   *  one. The old id is left behind, under every module (as listen-fire's
   *  host deletes a state id), unless another connection of the tenant holds it. */
  const withStateId = async (input: { tenant: string; name: string; module: AdapterModuleDefinition<LentFiles>; ref: string; credential: SecretFields }): Promise<{ fields: SecretFields; leftBehind: string | undefined }> => {
    const { tenant, name, module, ref, credential } = input;
    const stored = await storedStateId(ref);
    const connections = await store.connections.list(tenant);
    const current = connections.find((connection) => connection.name === name);
    const live = module.credentials[0]?.kind !== 'oauth2' && current?.credentialRef === ref && current.adapterType === module.manifest.adapterType;
    const kept = live ? stored : undefined;
    const fields = { ...credential, [STATE_ID_FIELD]: kept ?? randomUUID() };
    if (kept !== undefined || stored === undefined) return { fields, leftBehind: undefined };
    for (const other of connections) {
      if (other.name !== name && other.credentialRef !== undefined && (await storedStateId(other.credentialRef)) === stored) return { fields, leftBehind: undefined };
    }
    return { fields, leftBehind: stored };
  };

  /** Deletes every module's state under the id; a failure names the id, which no stored credential names any more. */
  const deleteLeft = async (left: { tenant: string; stateId: string }, consequence: string): Promise<void> => {
    try {
      await keptState.deleteState(left);
    } catch (cause) {
      throw new Error(`deleting the module state under state id "${left.stateId}" failed: ${consequence}`, { cause });
    }
  };

  /** The state id a connection's credential reaches, unless another connection of the tenant holds the same id. */
  const stateEndingWith = async (tenant: string, name: string): Promise<string | undefined> => {
    const connections = await store.connections.list(tenant);
    const leaving = connections.find((connection) => connection.name === name);
    if (leaving?.credentialRef === undefined) return undefined;
    const registered = modules.get(leaving.adapterType);
    if (registered !== undefined && registered.statePackage === undefined) return undefined;
    const stateId = await storedStateId(leaving.credentialRef);
    if (stateId === undefined) return undefined;
    for (const other of connections) {
      if (other.name !== name && other.credentialRef !== undefined && (await storedStateId(other.credentialRef)) === stateId) return undefined;
    }
    return stateId;
  };

  const connectOrdered = async (tenant: string, { name, module, credential }: Parameters<EmbeddedHost['connect']>[1]): Promise<void> => {
    const stored: StoredConnection = { name, adapterType: module.manifest.adapterType };
    let leftBehind: string | undefined;
    if (credential === undefined) {
      // A connect that drops the credential ends it, as a disconnect does; its vault record, and the id in it, stay.
      leftBehind = await stateEndingWith(tenant, name);
    } else {
      if (Object.keys(credential).some((field) => field.toLowerCase() === STATE_ID_FIELD)) {
        throw new Error(`the credential for connection "${name}" names ${STATE_ID_FIELD}, which this host makes itself`);
      }
      refuseTokenFieldsGiven({ connection: name, module: module.name, declarations: module.credentials, given: credential });
      const given = withKeyFileRead(module, credential);
      // Before anything is stored: a key in a field the module is sent is refused by name, never said.
      sentFields(module.name, module.credentials, given);
      refuseUnlentAddress(module, given);
      stored.credentialRef = connectionKey(tenant, name);
      const kept = await withStateId({ tenant, name, module, ref: stored.credentialRef, credential: given });
      leftBehind = kept.leftBehind;
      await vault.put(stored.credentialRef, kept.fields);
    }
    await store.connections.put(tenant, stored);
    forget(tenant, name);
    // After the new sign in is stored: a delete that fails leaves the old state under an id nothing reaches.
    if (leftBehind !== undefined) await deleteLeft({ tenant, stateId: leftBehind }, `connection "${name}" stands, and the old values were not deleted`);
  };

  const disconnectOrdered = async (tenant: string, name: string): Promise<void> => {
    // Before the connection goes: a delete that fails leaves the connection, and its state, as they were.
    const ending = await stateEndingWith(tenant, name);
    if (ending !== undefined) await deleteLeft({ tenant, stateId: ending }, `connection "${name}" stays, and its values were not deleted`);
    await store.connections.remove(tenant, name);
    forget(tenant, name);
  };

  return {
    async connect(tenant, options) {
      if (modules.get(options.module.manifest.adapterType) !== options.module) {
        throw new Error(`module ${options.module.name} is not among the host's modules: add it to createEmbeddedHost({ modules })`);
      }
      await ordered(connectionKey(tenant, options.name), () => connectOrdered(tenant, options));
    },

    disconnect: (tenant, name) => ordered(connectionKey(tenant, name), () => disconnectOrdered(tenant, name)),

    tokenDeclarationOf(module, given = {}) {
      refuseDeclared(module);
      const named = approvedFor(module);
      return module.credentials.flatMap((declared) => {
        if (declared.kind !== 'jwtBearer') return [];
        const declaration = given.oauthTokenUrl === undefined ? declared : withTokenAddressOverride(module.name, declared, given.oauthTokenUrl, { allowOverride: tokenSettings.allowTokenAddressOverride });
        const pin = tokenPinOf(declaration, named);
        return [{ credential: declared.name, module: named, declaration, canonical: canonicalDeclaration(declaration, named), digest: pin.digest, fields: pinFields(pin) }];
      });
    },

    schemaChanged(tenant) {
      forgetDescribed(tenant);
    },

    catalog,

    async save(tenant, { name, source }) {
      const reads = await readsOf(tenant, { source, languageVersion: ENGINE_VERSION });
      const snapshot = await catalogFor(tenant, { purpose: 'now', ...(reads !== undefined ? { uses: reads } : {}) });
      let answer: ReturnType<typeof checkAnswerInRust>;
      try {
        // The engine's own check, kept as the cache its runs and wakes are
        // handed; a text it refuses is checked again here to say why.
        const check = { source, catalog: snapshot, languageVersion: ENGINE_VERSION };
        answer = keptChecks.answerOf(check) ?? checkAnswerInRust(check);
      } catch (error) {
        if (error instanceof MovementEngineError) return { saved: false, problems: [error.message] };
        throw error;
      }
      const listens = listenPlansOf(answer);
      const problems = listens.flatMap(unfiredHere);
      if (problems.length > 0) return { saved: false, problems };
      const saved = { name, source, languageVersion: ENGINE_VERSION, listens, landingTypes: landingTypesOf(answer) };
      await store.programs.put(tenant, saved);
      noteUses(tenant, saved, keptChecks.entryOf({ source, catalog: snapshot, languageVersion: ENGINE_VERSION }));
      return { saved: true, listens: listens.length };
    },

    async recheck(tenant, { name }) {
      const saved = (await store.programs.list(tenant)).find((p) => p.name === name);
      if (saved === undefined) return null;
      const uses = usesOf(tenant, saved) ?? (await readsOf(tenant, saved));
      const snapshot = await catalogFor(tenant, { purpose: 'now', again: true, ...(uses !== undefined ? { uses } : {}) });
      const input = { source: saved.source, catalog: snapshot, languageVersion: saved.languageVersion };
      const answer = keptChecks.checkAgain(input);
      const entry = keptChecks.entryOf(input);
      if (entry !== undefined) noteUses(tenant, saved, entry);
      return answer;
    },

    async dispatch(tenant, delivery) {
      await refuseMisaddressed(tenant, delivery);
      return deliver(tenant, { programs: await store.programs.list(tenant), delivery, source: 'emit', readsReturned: false });
    },

    async run(tenant, { program: name, text, readsReturned, seed }) {
      refuseUnreadableReadsReturned(readsReturned);
      if (seed !== undefined && !(Number.isSafeInteger(seed) && seed >= 0)) throw new Error(`seed ${seed}: a whole number from 0 to ${Number.MAX_SAFE_INTEGER}`);
      const program = (await store.programs.list(tenant)).find((p) => p.name === name);
      if (program === undefined) return [];
      const delivery = { adapterType: MANUAL, arrivals: [invocationOf({ firedAt: now(), ...(text !== undefined ? { text } : {}) })] };
      return (await deliver(tenant, { programs: [program], delivery, source: 'cli', readsReturned: readsReturned === true, ...(seed !== undefined ? { seed } : {}) })).runs;
    },

    async tick(at = now()) {
      await sweepArrivals(store.runHost, marks);
      return stepWork({ dueBy: at.toISOString() });
    },

    async unfinishedRuns(tenant, program) {
      const { runs } = store;
      if (runs.list === undefined) throw new Error(missingMethods('unfinishedRuns', ['runs.list']));
      const listed = await Promise.all(
        (await runs.list({ tenant, program })).map(async (run): Promise<UnfinishedRun[]> => {
          const status = await statusOf(run.runId);
          if (status !== 'parked' && status !== 'running') return [];
          const leaves = await store.runHost.parks.leaves({ runId: run.runId, parkedOnly: true });
          return [
            {
              runId: run.runId,
              program: run.program,
              movement: run.movement,
              state: status === 'parked' ? 'waiting' : 'running',
              languageVersion: run.input.languageVersion,
              sourceHash: textHashOf(run.input.source),
              startedAt: run.input.firedAt ?? fail(`run ${run.runId} was kept without the instant it fired`),
              waitsFor: leaves.map(({ reason, wakeAt }) => ({ reason, ...(wakeAt !== null ? { wakeAt } : {}) })),
            },
          ];
        }),
      );
      return listed.flat();
    },

    async cancel(tenant, runId) {
      const { runs } = store;
      if (runs.requestCancel === undefined || runs.cancelRequested === undefined) {
        throw new Error(missingMethods('cancel', [...(runs.requestCancel === undefined ? ['runs.requestCancel'] : []), ...(runs.cancelRequested === undefined ? ['runs.cancelRequested'] : [])]));
      }
      const run = await runs.get(runId);
      const status = run === null || run.tenant !== tenant ? null : await statusOf(runId);
      if (status === null) return 'noSuchRun';
      if (status === 'completed' || status === 'failed') return 'alreadyFinished';
      stampedHere.add(runId);
      await runs.requestCancel({ runId });
      // The lease is the one change in the store a wake makes before it
      // steps: whoever takes it first wins. A wake that won finds the stamp
      // as it starts or at its next ask; a run in its first step holds no
      // lease and is not parked, so it is left to its stamp too.
      const ended = await withRunLease(store.runHost.leases, runId, async (lease) => {
        if ((await statusOf(runId)) !== 'parked') return false;
        await failRun(runHost, { runId, message: CANCELLED_BY_OPERATOR, fence: lease.token });
        return true;
      });
      if (ended.kind === 'busy' || !ended.value) {
        // The stamp is in the store; memory is for a step of this process.
        if (!segmentsHere.has(runId)) stampedHere.delete(runId);
        return 'cancelRequested';
      }
      stampedHere.delete(runId);
      return 'cancelled';
    },
  };
}

/** How often a run's step reads its stamp from the store by default: once per
 *  three seconds, as the contract's production host debounces it. */
const STAMP_READ_EVERY_SECONDS = 3;

/** A text by its content: `sha256:` and the hex of its UTF-8 bytes, as a
 *  park names the library texts it pins. */
function textHashOf(source: string): string {
  return `sha256:${createHash('sha256').update(source, 'utf8').digest('hex')}`;
}

/** Why `entry` fails over an embedder's store that lacks `methods`; every other entry works without them. */
function missingMethods(entry: string, methods: readonly string[]): string {
  return `${entry} needs the store's ${methods.join(' and ')}, which this store does not have: add ${methods.length === 1 ? 'it' : 'them'} (docs/embedding.md)`;
}

/** A fresh seed for a run: 53 bits from the platform's source of randomness,
 *  the most a JSON number holds exactly. */
function freshSeed(): number {
  const [high = 0, low = 0] = globalThis.crypto.getRandomValues(new Uint32Array(2));
  return (high & 0x1fffff) * 2 ** 32 + low;
}

type Stamps = ReturnType<typeof checkAnswerInRust>['stamps'];

/** A saved listen as a delivery routes it: why this host would not fire it
 *  as written, if it would not (`unfiredHere`); and the node it states its
 *  landing is, read once, or why it could not be. */
interface ReadListen extends PlannedListen {
  refused?: string;
  landing?: DeclaredNode | { unread: string };
}

/** A saved program as a delivery reads it: its parse, its listens on a
 *  traversal and those in the retired settings form; or, for one saved
 *  before this release or under a pin it does not read, why it runs nothing. */
type ReadProgram = ReadableProgram | { readable: false; why: string };
interface ReadableProgram {
  readable: true;
  program: Program;
  listens: ReadListen[];
  settings: SettingsListen[];
}

/** A listen in the retired settings form (`listen to x { … }`): the module of
 *  the connection it names, and what it would fire. */
interface SettingsListen {
  adapter: string;
  instance: string;
  movement: string;
}

type Program = ReturnType<typeof parsePinned>;

/** A run a delivery's arrival starts: the listen it runs, the arrival (by its
 *  place in the delivery), the run's id, and the arrival's receipt. */
interface MintedRun {
  saved: SavedProgram;
  /** The program's content (`contentKeyOf`). */
  key: string;
  program: Program;
  listen: PlannedListen;
  arrival: Exclude<Arrival, { gone: true }>;
  index: number;
  runId: string;
  receipt: string;
}

/** How many programs' readings a host keeps. */
const READINGS_KEPT = 1000;

/** How many passed checks a host keeps, unless its options say. */
const CHECKS_KEPT = 1000;

/** How old, in seconds, a connected system's description may be when a run
 *  starts, unless the host's limits say (`describedForRunSeconds`). */
const DESCRIBED_FOR_RUN_SECONDS = 3600;

/** The same while an author edits (`describedForEditingSeconds`). */
const DESCRIBED_FOR_EDITING_SECONDS = 300;

/** A description this young counts as fetched just now, so a burst of saves
 *  or editor loads asks the system once (`describedJustNowSeconds`). */
const DESCRIBED_JUST_NOW_SECONDS = 5;

/** How long a system that failed to describe is not asked again by a run,
 *  so a vendor that is down is not asked at every catalog read of every run
 *  (`describedAfterFailureSeconds`). */
const DESCRIBED_AFTER_FAILURE_SECONDS = 60;

/** What a saved program reads as: its name (its listens' pipelines name it),
 *  its source, its pin and its plans. */
function contentKeyOf(saved: SavedProgram): string {
  return createHash('sha256')
    .update(JSON.stringify([saved.name, saved.source, saved.languageVersion, saved.listens ?? null, saved.landingTypes ?? null]))
    .digest('hex');
}

/** `saved` read on its own: its store is the embedder's, so it is checked
 *  here. One that does not read runs nothing, and says how to mend it; the
 *  tenant's other programs are read regardless. */
function readProgram(saved: SavedProgram): ReadProgram {
  const remedy = 'save it again; until then it runs nothing';
  const plans = listenPlanSchema.array().safeParse(saved.listens);
  if (!plans.success) return { readable: false, why: `${saved.name}: saved before this release, without the plan of each listen: ${remedy}` };
  try {
    const program = parsePinned({ source: saved.source, languageVersion: saved.languageVersion });
    const listens = plannedListensOf({ file: saved.name, program, plans: plans.data }).map((listen): ReadListen => {
      const refused = unfiredHere(listen.plan);
      const { landing } = listen.plan;
      return {
        ...listen,
        ...(refused.length > 0 ? { refused: refused.join('; ') } : {}),
        ...(landing !== undefined ? { landing: declaredLanding(saved, landing) } : {}),
      };
    });
    return { readable: true, program, listens, settings: settingsListensOf(program) };
  } catch (error) {
    return { readable: false, why: `${saved.name}: ${messageOf(error)}: ${remedy}` };
  }
}

/** The node a listen states its landing is, read once by the types its
 *  save kept; or why it cannot be read (a node the program imports from
 *  another file, which this host never keeps, or a field only the check
 *  types in a program saved without them), which skips that listen alone. */
function declaredLanding(saved: SavedProgram, node: string): DeclaredNode | { unread: string } {
  try {
    return landingNode({ source: saved.source, node, ...(saved.landingTypes !== undefined ? { types: saved.landingTypes } : {}) });
  } catch (error) {
    return { unread: messageOf(error) };
  }
}

/** The program's listens in the retired settings form, each with the module
 *  of the connection it names (one naming no connection is the checker's to
 *  refuse). */
function settingsListensOf(program: Program): SettingsListen[] {
  const constructionOf = listenConstructionsOf(program);
  return program.statements.flatMap((statement) => {
    if (statement.kind !== 'listen' || statement.path !== undefined) return [];
    const construction = constructionOf(statement.instance);
    return construction === undefined ? [] : [{ adapter: construction.adapter, instance: statement.instance, movement: statement.movement }];
  });
}

/** What is said of a listen in the retired settings form when its module delivers. */
function settingsLine(program: string, listener: SettingsListen): string {
  return `${program}:${listener.movement}: \`listen to ${listener.instance} { … }\` is in the retired settings form, which this host fires only as a listen on a traversal: write it as one and save it again; until then it runs nothing`;
}

/** A record handed to a run at delivery (a trigger's landing, or a record
 *  its arrival carries), as `awaitKeys` is asked for it; none for a landing
 *  that names no record (crates/lf/src/doors.rs `head_of_landing`). */
function headOf(landing: AwaitLanding | null): AwaitHead | undefined {
  if (landing === null) return undefined;
  const { recordId, recordType, fields } = landing;
  if (recordId === undefined || recordId === '') return undefined;
  return { recordId, headData: fields, ...(recordType !== undefined && recordType !== '' ? { recordType } : {}) };
}

/** Why this host would not fire `plan` as it is written, if it would not.
 *  listen-fire alone lists the members of an earlier hop whose WHERE an
 *  arrival cannot be judged by (a `resolved` hop the last edge does not
 *  carry): judged here with that hop unjudged, it would fire under every
 *  member. One whose record the arrival carries is judged on it. */
function unfiredHere(plan: ListenPlan): string[] {
  const resolved = [...new Set(memberPlans(plan).flatMap((member) => member.hops.filter((hop, i) => hop.judged === 'resolved' && !carriesHop(member, i)).map((hop) => hop.edge)))];
  if (resolved.length === 0) return [];
  return [
    `the listen that fires ${plan.movement} filters ${resolved.map((edge) => `\`${edge}\``).join(', ')} by a WHERE its module's arrivals do not carry the record for: only listen-fire lists those members to judge it, and this host would fire under every one. Filter that hop on the landing's fields instead, or run the listen on listen-fire`,
  ];
}

/** Whether the last edge of `plan` (one traversal) carries hop `i`'s record:
 *  the k-th hop on an edge name is the k-th carried record of it, as the
 *  judge reads them. */
function carriesHop(plan: ListenPlan, i: number): boolean {
  const edge = plan.hops[i].edge;
  const nth = plan.hops.slice(0, i).filter((earlier) => earlier.edge === edge).length;
  return (plan.carries ?? []).filter((carried) => carried === edge).length > nth;
}

/** The work this host queues: the run host's, and the runs a delivery queued. */
type EmbeddedWorkKind = RunHostWorkKind | typeof FIRE_EVENT_WORK_KIND;

/** A due row, and the run it steps or starts. */
type DueRow =
  | { kind: typeof FIRE_EVENT_WORK_KIND; fire: FireRow }
  | { kind: typeof WAKE_AWAIT_WORK_KIND; run: EmbeddedRun; wake: WaitWake }
  | { kind: typeof RESUME_TIMER_WORK_KIND | typeof SETTLE_RACE_WORK_KIND; run: EmbeddedRun };

function tenantOf(row: DueRow): string {
  return row.kind === FIRE_EVENT_WORK_KIND ? row.fire.tenant : row.run.tenant;
}

/** A run a delivery queued (its `fire_event` row's payload): the listen of
 *  the tenant's program it runs (by its pipeline), the arrival that fired it,
 *  the run's id and the arrival's receipt, the kept delivery, and the mark
 *  before the delivery's arrivals, which the store adds as it keeps the row. */
interface FireRow {
  tenant: string;
  program: string;
  pipeline: string;
  arrival: Exclude<Arrival, { gone: true }>;
  runId: string;
  receipt: string;
  deliveryId: string;
  arrivalMark: number;
}

/** The `fire_event` row of the run `runId`. */
function fireKeyOf(runId: string): string {
  return `${FIRE_EVENT_WORK_KIND}:${runId}`;
}

/** A `fire_event` row's payload as this host queued it, or null. */
function fireRowOf(payload: unknown): FireRow | null {
  if (typeof payload !== 'object' || payload === null) return null;
  const text = (key: string): string | null => {
    const value: unknown = Reflect.get(payload, key);
    return typeof value === 'string' ? value : null;
  };
  const [tenant, program, pipeline, runId, receipt, deliveryId] = ['tenant', 'program', 'pipeline', 'runId', 'receipt', 'deliveryId'].map(text);
  const arrivalMark: unknown = Reflect.get(payload, 'arrivalMark');
  const arrival = WireArrival.safeParse(Reflect.get(payload, 'arrival'));
  if (tenant === null || program === null || pipeline === null || runId === null || receipt === null || deliveryId === null) return null;
  if (typeof arrivalMark !== 'number' || !arrival.success || 'gone' in arrival.data) return null;
  return { tenant, program, pipeline, arrival: arrival.data, runId, receipt, deliveryId, arrivalMark };
}

function fail(message: string): never {
  throw new Error(message);
}

function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** An outcome without what the function returned, as a store keeps it. */
function keptOf(outcome: EmbeddedRunOutcome['outcome']): EmbeddedRunOutcome['outcome'] {
  if (!outcome.ok) return outcome;
  const { returned: _returned, returnedUnwritable: _unwritable, ...kept } = outcome;
  return kept;
}

function namesOf(run: EmbeddedRun): Pick<EmbeddedRunOutcome, 'runId' | 'tenant' | 'program' | 'movement'> {
  return { runId: run.runId, tenant: run.tenant, program: run.program, movement: run.movement };
}

/** How many times a load tries to store a state id over a record that changed under it. */
const STATE_ID_WRITE_ATTEMPTS = 3;

/** What the id step of a load found: whether the connection has a state id. */
type IdStep = { hasStateId: boolean; version?: string | undefined };

/** A view of `backend` that moves `record.version` along with this process's own
 *  stored writes: a write made at the version the load holds is the load's own
 *  doing (a token refresh), so only another writer's change makes it stale. */
function followingOwnWrites(backend: SecretsBackend, record: { version: string | undefined }): SecretsBackend {
  const following = (store: SecretsBackend): SecretsBackend => ({
    resolve: (ref) => store.resolve(ref),
    writeBack: async (ref, fields, expectedVersion) => {
      const outcome = await store.writeBack(ref, fields, expectedVersion);
      if (outcome.kind === 'written' && expectedVersion === record.version) record.version = outcome.record.version;
      return outcome;
    },
    assertWritable: async (ref) => store.assertWritable?.(ref),
    // A store with no lock of its own is the family's single flight, which `body(store)` is too.
    exclusive: (ref, body) => (store.exclusive === undefined ? body(store) : store.exclusive(ref, (view) => body(following(view)))),
  });
  return following(backend);
}

/** A credential whose address (its module's `addressField`) the module's loader will not lend is refused by name, as
 *  each call would refuse it: a tenant's address is lent over https on port 443 only, unless the embedding program
 *  loaded the module with `lendAnyAddress`. */
function refuseUnlentAddress(module: AdapterModuleDefinition<LentFiles>, given: SecretFields): void {
  const field = module.addressField;
  const address = field === undefined ? undefined : addressIn(given, field);
  if (field === undefined || address === undefined || address === '') return;
  // Which of two spellings a call reads would depend on the order the vault stores them in.
  if (Object.keys(given).filter((name) => name.toLowerCase() === field.toLowerCase()).length > 1) {
    throw new Error(`module "${module.name}": the credential has more than one field named "${field}" (names differing only in letter case)`);
  }
  const lent = lentAddress({ module: module.name, field, address, lendAnyAddress: module.lendAnyAddress === true });
  if (lent.kind === 'refused') throw new Error(lent.why);
}

/** A credential as given at connect, with Google's whole key file in a jwtBearer key field read into the
 *  key and the account's email; the rest of the file is not kept. */
function withKeyFileRead(module: AdapterModuleDefinition<LentFiles>, credential: SecretFields): SecretFields {
  const declared = module.credentials[0];
  if (declared?.kind !== 'jwtBearer') return credential;
  const typed = credential[declared.jwtBearer.key];
  const read = typed === undefined ? undefined : fromKeyFile(declared, typed);
  return read === undefined ? credential : { ...credential, ...read };
}

/** The state id a credential's fields hold: a non-empty text, else none. */
function stateIdIn(fields: Readonly<Record<string, unknown>>): string | undefined {
  const id = fields[STATE_ID_FIELD];
  return typeof id === 'string' && id !== '' ? id : undefined;
}

/** One tenant's connection, as a key no other tenant's can share. */
function connectionKey(tenant: string, name: string): string {
  return `${encodeURIComponent(tenant)}/${encodeURIComponent(name)}`;
}

/** Every family of an embedded host's store, in memory: one process. */
export function memoryEmbeddedHostStore(options: { now?: () => number } = {}): EmbeddedHostStore {
  const connections = new Map<string, Map<string, StoredConnection>>();
  const programs = new Map<string, Map<string, SavedProgram>>();
  const runs = new Map<string, EmbeddedRun>();
  const stamps = new Set<string>();
  const tenantMap = <T>(maps: Map<string, Map<string, T>>, tenant: string): Map<string, T> => {
    const known = maps.get(tenant);
    if (known !== undefined) return known;
    const created = new Map<string, T>();
    maps.set(tenant, created);
    return created;
  };
  return {
    connections: {
      put: async (tenant, connection) => void tenantMap(connections, tenant).set(connection.name, { ...connection }),
      remove: async (tenant, name) => void tenantMap(connections, tenant).delete(name),
      list: async (tenant) => [...tenantMap(connections, tenant).values()],
    },
    programs: {
      put: async (tenant, program) => void tenantMap(programs, tenant).set(program.name, program),
      list: async (tenant) => [...tenantMap(programs, tenant).values()],
    },
    runs: {
      put: async (run) => void runs.set(run.runId, { ...run }),
      get: async (runId) => {
        const run = runs.get(runId);
        return run === undefined ? null : { ...run };
      },
      list: async ({ tenant, program }) => [...runs.values()].filter((run) => run.tenant === tenant && run.program === program).map((run) => ({ ...run })),
      requestCancel: async ({ runId }) => void stamps.add(runId),
      cancelRequested: async ({ runId }) => stamps.has(runId),
    },
    runHost: memoryRunHostStore(options.now !== undefined ? { now: options.now } : {}),
  };
}
