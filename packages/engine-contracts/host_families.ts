// The host's families, as data: what every request and answer carries, the
// shapes that cross on their own (a segment's opening, an adapter resolution,
// a binding endpoint, a wake), and the manifest of every family and method.
// The full `EngineHost` interface — each method over the engine's own value
// types — is the engine's (lf-platform's apps/api `movement_engine/host.ts`), which the
// compiler holds equal to the manifest here.

import type { LanguageVersion } from 'movement-lang';

import type { Budget, CostLine } from './cost';
import type { MethodName, WriteRefusal } from './protocol';
import type { TenantId } from './tenant';

// ── Priced calls ────────────────────────────────────────────────────────────
//
// Every host call that may cost money takes the run's remaining budget in and
// answers what it spent. The host refuses priced work past the budget with a
// `budget` refusal carrying what it spent first; the engine keeps the run's
// account and raises the cap from it.

/** A priced call's request: the engine's input and the run's remaining budget. */
export type Priced<Input> = Input & { budget: Budget };

// ── Segments ────────────────────────────────────────────────────────────────
//
// Every host call names the segment it is made for (`segment.open` answers
// the id; one segment per open). The host maps the segment to its run and its
// tenant, so no request repeats the tenant.

/** What every request carries: the segment it is made in. */
export interface InSegment {
  segmentId: string;
}

/** A request, named by its segment. */
export type Scoped<Input> = Input & InSegment;

/** A family as the host serves it: the engine's own view of it
 *  (`ParkSink`, `CancelGate`, …), each method's one request naming the
 *  segment. A method the engine calls with no argument takes the segment
 *  alone. */
export type SegmentScoped<Family> = {
  [Method in keyof Family]: NonNullable<Family[Method]> extends (...args: infer Args) => infer Answer
    ? (input: Scoped<Args extends [infer Input] ? Input : unknown>) => Answer
    : never;
};

/** A priced call's answer and what the call spent, by source. Absent ⇒ it
 *  spent nothing. */
export type Costed<Output> = Output & { cost?: CostLine[] };

/**
 * Why a host call did not answer, as data. The engine maps each kind onto its
 * own control flow; nothing thrown on the host side is recognised by class on
 * the engine side.
 *
 *  - `call_ceiling`: the segment made as many third-party calls as one segment
 *    may. The engine fails the run with the message, and `onError` never
 *    forgives it.
 *  - `request_limit`: the run made as many requests to outside systems as one
 *    run may (`maxRunRequests` in listen-fire's `lf.yaml`), under the failure's
 *    `name`, `RunRequestLimitExceeded`. The engine fails the run with the
 *    message, and `onError` never forgives it. Only listen-fire's host answers it.
 *  - `budget`: priced work refused because the run's budget is spent. The
 *    engine charges what the call spent first and raises the run's cap. Only
 *    a priced call answers it.
 *  - `adapter_error`: the adapter failed; the engine fails the statement with
 *    the message, as it would any error, under the failure's own `name`.
 */
export interface HostCallError {
  kind: 'call_ceiling' | 'request_limit' | 'adapter_error' | 'budget';
  message: string;
  /** The failure's own name on the host (`SlackApiError`), when it is not a
   *  plain `Error`. */
  name?: string;
  /** What else the host knows of the failure. */
  detail?: HostErrorDetail;
}

/** A failure's particulars that a caller may branch on or report: the HTTP
 *  status the remote answered, its error code, and, when a module refused a
 *  write with a kind, that refusal in the one shape every host hands on. */
export interface HostErrorDetail {
  status?: number;
  code?: string;
  /** The module's own sentence is `message`: the host's `message` wraps it. */
  refusal?: WriteRefusal;
}

/** Why an adapter call did not answer. `budget` is a model ask of the module
 *  that was refused past the budget the call carried. */
export type AdapterCallError = HostCallError & { kind: 'call_ceiling' | 'request_limit' | 'adapter_error' | 'budget' };

/** A priced call refused past the budget, with what it spent before the
 *  refusal. */
export type BudgetRefusal = Costed<{ error: HostCallError & { kind: 'budget' } }>;

/** A priced call's whole answer: what it was asked for, or the refusal. */
export type PricedAnswer<Output> = Costed<Output> | BudgetRefusal;

/** What the engine asks of an adapter instance. */
export interface AdapterResolution {
  /** The instance's slug: a JSON value the host keys its registry by,
   *  normally text. One a program reads from a value is whatever the value
   *  holds (absent where it holds none). */
  adapterType?: unknown;
  credentialsId?: string;
  /** Non-credential construction args (unquoted) — the instance's entry
   *  position (Sheets' `spreadsheet:`). Position-free adapters ignore it. */
  constructionArgs?: Record<string, string>;
  role: 'source' | 'target';
  /** Rehearse its writes: the host wraps the instance so a create, update,
   *  delete, link or unlink is captured (the host's write sink), never made,
   *  and reads still answer from the live system. */
  dryRun?: boolean;
}

/**
 * The adapter protocol's methods the engine may call on an instance, by name
 * (the protocol's own `METHODS`, `./protocol.ts`). Three
 * are not here: `manifest`, which `adapters.resolve` answers as data;
 * `iterateRelated`, whose async iterable never crosses — the engine walks a
 * traversal page by page with `iterateRelatedPage`; and `resolveFileRef`,
 * whose answer is a byte stream — bytes stay on the host, which redeems a
 * file's descriptor itself (`files.resolveFileText`, a target's upload).
 */
export const ADAPTER_METHODS = [
  'listEntryPoints',
  'describe',
  'edgesFrom',
  'resolveEntity',
  'getFieldValue',
  'getRelated',
  'iterateRelatedPage',
  'preprocessInbound',
  'listEventTypes',
  'createRecord',
  'updateRecord',
  'deleteRecord',
  'linkRecords',
  'unlinkRecords',
  'ensureEventSubscription',
  'removeEventSubscription',
  'awaitKeys',
  'readRecord',
  'translateFilter',
  'getDedupRules',
  'describeOpaqueId',
  'invokeFieldFunction',
] as const satisfies readonly MethodName[];

export type AdapterMethod = (typeof ADAPTER_METHODS)[number];

/** What a segment is opened for. */
export interface SegmentOpening {
  /** The run, when it has one (a test or dry run may not). */
  runId?: string;
  /** The tenant the segment is opened for: opaque to the engine. */
  teamId: TenantId;
  /** The movement's pin, which an adapter's version conditionals read. */
  languageVersion: LanguageVersion;
  /** The host families version the engine speaks (`HOST_FAMILIES_VERSION`);
   *  a host refuses one it does not serve. */
  hostFamiliesVersion: number;
}

/**
 * One fully-qualified record position — a binding endpoint. NOT (system,
 * recordId): the same record id in a different Airtable base is a different
 * record, so the endpoint carries the instance's identity too. Construction
 * config is the raw, un-normalized args the engine already holds; the store
 * canonicalizes it.
 */
export interface BindingEndpoint {
  /** Adapter slug (any casing — the store normalizes it). */
  adapterType: string;
  /** The credential's stable identity, when the instance has one. Absent for
   *  construction-free intrinsics (manual, cron) and the KG. */
  credentialId?: string;
  /** The instance's construction config (the Airtable base, the Slack
   *  workspace, …) — the args the movement's construction call carried; the
   *  credential arg is carried separately via `credentialId`. Omit / `{}` when
   *  none. */
  constructionConfig?: Record<string, unknown>;
  /** The STABLE INTERNAL type id (already resolved natural→internal), so a
   *  type rename never orphans a binding. */
  typeId: string;
  /** The stable external record id (KG node id when this endpoint is the KG). */
  recordId: string;
}

/** An endpoint as the store keeps it: the instance canonicalized into one
 *  key. A counterpart comes back in this form, and the engine can hand it
 *  back (to delete a stale binding) without reversing the key. */
export interface EncodedEndpoint {
  adapterType: string;
  instanceKey: string;
  typeId: string;
  recordId: string;
}

/** The symmetric correspondence store a `write … bind other { … }` keeps:
 *  "this record IS the counterpart of that one", in the segment's tenant. */
export interface RecordBindings {
  record(input: { from: BindingEndpoint; to: BindingEndpoint }): Promise<void>;
  /** The record bound to `endpoint`, restricted to `counterpart`'s instance and
   *  type when given; the most recently bound when there are several. */
  findBoundCounterpart(input: {
    endpoint: BindingEndpoint;
    counterpart?: Omit<BindingEndpoint, 'recordId'>;
  }): Promise<EncodedEndpoint | null>;
  delete(input: {
    from: BindingEndpoint | EncodedEndpoint;
    to: BindingEndpoint | EncodedEndpoint;
  }): Promise<void>;
}

/** The wait an await parked on, as `park.wake` takes it: "resume the run
 *  parked on this wait" (the run is the segment's). */
export interface AwaitWakeRequest {
  /** The wait's id, as `park.waits.open` answered it. */
  waitId: string;
}

/** One arrival a wait has yet to judge (`park.waits.arrivals`). */
export interface LoggedArrival {
  seq: number;
  identity: string;
  version?: string | null;
  /** `{ recordId?, recordType?, fields }`, or null when the module reported none. */
  landing: { recordId?: string; recordType?: string; fields: Record<string, unknown> } | null;
}

/** A run's waits on listenable edges (docs/contracts/host-families.md,
 *  `park.waits`): opened where a record enters the run, read at the `await`.
 *  Absent ⇒ the run opens no waits, and an await on an adapter's edge fails
 *  as unsupported. */
export interface HostWaits {
  /** The arrival log's mark now: every arrival logged after it is above it. */
  mark(): Promise<{ mark: number }>;
  /** The segment's run waits on `edge` of the record the module keys `key`,
   *  reading what arrived after `since`; a wait already there is kept.
   *  `gone: true` instead of a key: the module said the record is gone, so
   *  nothing arrives on the wait, and the host strands a park on it.
   *  `recordId`: the record waited on, which a stranded wait names. */
  open(input: { adapterType: string; edge: string; since: number; recordId?: string } & ({ key: string } | { gone: true })): Promise<{ waitId: string }>;
  /** What the wait has yet to judge, in log order. */
  arrivals(input: { waitId: string }): Promise<{ arrivals: LoggedArrival[] }>;
  /** The wait judged an arrival: whether it counts. */
  note(input: { waitId: string; identity: string; version?: string; matched: boolean }): Promise<{ counts: boolean }>;
}

/** Cross-run write locks, by segment. A token stands for one acquire. */
export interface HostLocks {
  acquire(input: Scoped<{ names: readonly string[] }>): Promise<{ token: string }>;
  release(input: Scoped<{ token: string }>): Promise<void>;
}

/** The host's clock: the instant now, which the engine reads for a sleep's
 *  wake, a segment with no firing instant, and a measured duration. The
 *  engine reads no clock of its own. */
export interface HostClock {
  now(input: InSegment): Promise<{ nowIso: string }>;
}

/** The host's id minting: `count` fresh ids, each unique within the run's
 *  team (an extraction's resource ids). The engine mints no id of its own. */
export interface HostIds {
  mint(input: Scoped<{ count: number }>): Promise<string[]>;
}

/** A `fire`: a new run of a top level function, on the current text of the
 *  file that declares it. `file` is that file as an import names it, null
 *  for the run's own root file; `function` the name the file declares it by;
 *  `args` one saved descriptor per parameter in declared order, kept as a
 *  park state is (a file as its descriptor), to hand the new run as its `args`;
 *  `key` the fire's address (`s1.i0.s2`), the same each time one statement
 *  fires in one place. The run asking does not wait for the run. */
export interface FireRequest {
  file: string | null;
  function: string;
  /** Reached through an import of the file the fire is written in, so only
   *  an exported function may start (`fire_fits`'s `exported`). False for
   *  the fire's own file, including a library firing its unexported
   *  neighbour, whose `file` names that library all the same. */
  imported: boolean;
  args: unknown[];
  key: string;
}

/** The run a fire started, or why it started none: the asking run is at
 *  its host's cap, the function is gone or no longer exported (`missing`),
 *  or the arguments do not fit it as its file reads now (`misfit`). */
export type FireAnswer = { run: string } | { refused: 'cap' | 'missing' | 'misfit'; message: string };

/** The host's runs: starting one a `fire` asks for. Optional: a host without
 *  it fails every fire (`MOVENG_FIRE_UNSERVED`). */
export interface HostRuns {
  fire(input: Scoped<FireRequest>): Promise<FireAnswer>;
}

// ── The manifest ────────────────────────────────────────────────────────────

/**
 * The host's families and their methods: the contract docs/contracts/host-families.md
 * documents family by family, and the set the seam guard proves crosses as
 * JSON. `optional` marks a family an embedder may leave out (the engine takes
 * its no-substrate path) or, within `park.sink`, a method it may; `optionalMethods` marks the
 * methods of a required family an embedder may leave out.
 */
export const HOST_FAMILIES = {
  segment: { methods: ['open', 'close'] },
  adapters: { methods: ['resolve', 'call'] },
  'llm.extractCall': { methods: ['call'] },
  'llm.transforms': { methods: ['invoke', 'answer'], optionalMethods: ['answer'] },
  llm: { methods: ['arbitrateEntities'] },
  'park.sink': {
    optional: true,
    methods: [
      'recordJoin',
      'commitTimerPark',
      'commitAwaitPark',
      'decrementJoin',
      'persistBranchExport',
      'collectBranchExports',
      'cancelSubtrees',
      'commitSuspension',
      'commitLimitPause',
    ],
  },
  park: { methods: ['wake'] },
  'park.waits': { optional: true, methods: ['mark', 'open', 'arrivals', 'note'] },
  'park.sources': { optional: true, methods: ['save', 'load'] },
  'park.bindings': { methods: ['record', 'findBoundCounterpart', 'delete'] },
  'control.cancel': { methods: ['cancelled', 'cancelledNow'] },
  files: { methods: ['resolveFileText', 'render'] },
  locks: { methods: ['acquire', 'release'] },
  trace: { optional: true, methods: ['append'] },
  clock: { methods: ['now'] },
  ids: { methods: ['mint'] },
  runs: { optional: true, methods: ['fire'] },
} as const satisfies Record<string, { optional?: true; methods: readonly string[]; optionalMethods?: readonly string[] }>;

type Manifest = typeof HOST_FAMILIES;

/** Every method of every family, by its path (`park.sink.recordJoin`). */
export type HostFamilyMethodPath = {
  [F in keyof Manifest & string]: `${F}.${Manifest[F]['methods'][number]}`;
}[keyof Manifest & string];

/** The methods whose answer is nothing: over a wire their reply carries no
 *  value, and every other method's reply must. */
export const VOID_HOST_METHODS = [
  'park.sink.recordJoin',
  'park.sink.commitTimerPark',
  'park.sink.commitAwaitPark',
  'park.sink.persistBranchExport',
  'park.sink.cancelSubtrees',
  'park.sink.commitSuspension',
  'park.sink.commitLimitPause',
  'park.wake',
  'park.bindings.record',
  'park.bindings.delete',
  'locks.release',
  'trace.append',
] as const;

/** Each method's path (`park.sink.recordJoin`), from the manifest. */
export function hostMethodPaths(): string[] {
  return Object.entries(HOST_FAMILIES).flatMap(([family, { methods }]) => methods.map((method) => `${family}.${method}`));
}

/** Every method a host must serve: each method of every family the manifest
 *  does not mark optional, less the methods it marks optional within one. */
export function requiredHostMethodPaths(): string[] {
  return Object.entries(HOST_FAMILIES).flatMap(([family, spec]) => {
    if ('optional' in spec) return [];
    const skipped: readonly string[] = 'optionalMethods' in spec ? spec.optionalMethods : [];
    return spec.methods.filter((method) => !skipped.includes(method)).map((method) => `${family}.${method}`);
  });
}

/** The required methods `host` does not serve, by path: an engine refuses a
 *  host missing any (a host written against an earlier manifest) before it
 *  opens a segment. */
export function missingHostMethods(host: unknown): string[] {
  return requiredHostMethodPaths().filter((path) => !serves(host, path));
}

/** Every manifest method `host` serves, by path: what a host declares, read
 *  off its object (a recording's served methods; what an engine may ask of
 *  an optional family). */
export function servedHostMethods(host: unknown): string[] {
  return hostMethodPaths().filter((path) => serves(host, path));
}

function serves(host: unknown, path: string): boolean {
  let at: unknown = host;
  for (const key of path.split('.')) {
    if (typeof at !== 'object' || at === null) return false;
    at = Reflect.get(at, key);
  }
  return typeof at === 'function';
}
