// The run host's `system` unit, as `listen-fire` builds it in (crates/lf/src/system_unit.rs):
// the host's own events (a run failed, a wait lost its record, a release was
// applied) as a source every host has, which a movement listens to with no
// import and no `connect` (`listen to system-[e:Events WHERE e.Kind == "Run
// Failed"]-> fire report`). Its description is the one file both versions
// read (crates/lf/data/system_unit.json), and its poll cases are held to the
// other (crates/lf/testdata/system_unit/poll_cases.json).
//
// This host has no poller: the embedder keeps the facts (`SystemRecords`),
// calls `systemEvents` on its own schedule, keeps the cursor it answers, and
// hands the arrivals to `dispatch(tenant, { adapterType: 'system', arrivals })`.
// A host that hands in nothing has the unit in its catalog and no event ever
// arrives. A module the embedder registers under the adapter type `system`
// replaces the unit, as a project external of that name does in `listen-fire`.
//
// A run is failed, and a wait stranded, by many writers, and every one of
// them lands in the host's tables, so a poll over those tables since a mark
// catches them all. One poll per listen's kinds: it reads only the kinds the
// listen's WHERE names, and says so (`takenApplied`). A WHERE it cannot read
// leaves it reading every kind, and the host judges the WHERE itself.
//
// A program is never told about its own listen's failures: a handler that
// fails while reporting a failure would otherwise report itself, forever.
// Each event about a run is `notFor` the listen that started that run. A
// handler failing on ANOTHER listen's failures is a chain of runs, which the
// host's loop breaker caps: each event is `about` its run.
//
// The unit's description below repeats modules/system, which stays (private,
// unbundled) until the owner has it deleted.

import { BASE_RUNTIME_CAPABILITIES } from 'engine-contracts';
import type { PollEdgeAnswer } from 'module-kit';
import type { Adapter, AdapterManifest } from 'movement-engine/public/adapter';
import type { SchemaEntryPoint, SchemaTypeDescriptor } from 'movement-engine/public/catalog';

export const SYSTEM_ADAPTER_TYPE = 'system';

/** The root edge every event arrives on, and the record it lands on. */
export const EVENTS_EDGE = 'Events';
export const EVENT_TYPE = 'Event';

/** The field a listen narrows the kinds by. */
export const KIND_FIELD = 'Kind';

/** One kind of event: its name (the `Kind` an author writes) and what an
 *  author is told of it. */
export interface SystemEventKind {
  name: string;
  /** The stable lowercase id an event's id starts with. */
  id: string;
  description: string;
}

export const RUN_FAILED: SystemEventKind = {
  name: 'Run Failed',
  id: 'run_failed',
  description:
    'A run ended failed. A program is never told about the failures of its own listen, and a rehearsal (a dry run) failing is not reported.',
};

export const RUN_PAUSED: SystemEventKind = {
  name: 'Run Paused',
  id: 'run_paused',
  description:
    'A run paused at its cost limit, and stays paused until someone resumes it. `Reason` says what it spent and the limit. Arrives only from a host that pauses runs at a cost limit.',
};

export const VALIDATION_ISSUE: SystemEventKind = {
  name: 'Validation Issue',
  id: 'validation_issue',
  description:
    'A saved program does not validate cleanly under the running release, so it cannot be upgraded to it yet. `Reason` lists what to repair. Arrives only from a host that checks the programs it keeps.',
};

export const DEPRECATED_VERSION: SystemEventKind = {
  name: 'Deprecated Version',
  id: 'deprecated_version',
  description:
    'A saved program is written in a language version the running release deprecates; it still runs. Arrives only from a host that checks the programs it keeps.',
};

export const RELEASE_APPLIED: SystemEventKind = {
  name: 'Release Applied',
  id: 'release_applied',
  description: 'A new release is running. `Version` names it. Not about one program: `Automation` and `Run Id` are empty.',
};

export const WAIT_LOST_ITS_RECORD: SystemEventKind = {
  name: 'Wait Lost Its Record',
  id: 'wait_lost_its_record',
  description:
    'A run waits on a record that was deleted, so nothing will ever arrive on its wait (docs/contracts/stranded-waits.md). `Adapter`, `Edge` and `Record Id` say which wait; a `race` with a `sleep` is the way out. A program is never told about its own listen\'s waits.',
};

export const ARRIVAL_NOT_JUDGED: SystemEventKind = {
  name: 'Arrival Not Judged',
  id: 'arrival_not_judged',
  description:
    'A listen could not tell whether something that arrived fires it: its WHERE reads a field the module could not read (the provider did not answer a lookup), or a record the arrival does not carry. That listen ran nothing for it; the arrival\'s other listens ran as usual. `Listen`, `Delivery Id` and `Arrival Id` say which listen, which delivery and which arrival; `Attempt` is 0 as delivered, one more for each replay. Reported once per listen and arrival, and once more for each replay that still cannot judge it (the host puts the delivery through that listen again once the provider answers). A program is never told about its own listen\'s arrivals.',
};

export const SYSTEM_EVENT_KINDS: readonly SystemEventKind[] = [RUN_FAILED, RUN_PAUSED, VALIDATION_ISSUE, DEPRECATED_VERSION, RELEASE_APPLIED, WAIT_LOST_ITS_RECORD, ARRIVAL_NOT_JUDGED];

/** What `Kind` an omitted kind means in a 0.12 listen (`listen to system {}`). */
export const DEFAULT_KIND = RUN_FAILED;

/** Every event's fields, as their names: what a landing carries. */
export interface SystemEventFields {
  'Event Id': string;
  Kind: string;
  Automation: string;
  'Automation Id': string;
  /** Empty when the event concerns no run. */
  'Run Id': string;
  /** The release's version; empty when the event concerns none. */
  Version: string;
  Reason: string;
  /** A link to where a person sees it; empty where the host has no such page. */
  Url: string;
  /** ISO instant, UTC. */
  At: string;
  /** For a wait that lost its record: the module its record is in; else empty. */
  Adapter: string;
  /** For a wait that lost its record, the edge it waits on; for an arrival not judged, the edge it arrived on. */
  Edge: string;
  /** For a wait that lost its record, the deleted record; for an arrival not judged, the record that landed. */
  'Record Id': string;
  /** For an arrival not judged: the listen, by its pipeline; else empty. */
  Listen: string;
  /** For an arrival not judged: the kept delivery it came in; else empty. */
  'Delivery Id': string;
  /** For an arrival not judged: the arrival, as the listen names it (its edge, record, identity and version); else empty. */
  'Arrival Id': string;
  /** For an arrival not judged: 0 as delivered, one more for each replay that still could not judge it; else 0. */
  Attempt: number;
}

/** The fields' declarations, in the order a handler reads them. */
export const SYSTEM_EVENT_FIELDS: ReadonlyArray<{ name: keyof SystemEventFields; kind: 'string' | 'number' | 'date' | 'enum'; description: string }> = [
  { name: 'Event Id', kind: 'string', description: 'Names the event: the same on every poll that finds it.' },
  { name: 'Kind', kind: 'enum', description: 'Which thing happened. A listen names the kinds it wants: `e.Kind == "Run Failed"`, or `e.Kind IN [...]`.' },
  { name: 'Automation', kind: 'string', description: 'The program the event is about (its movement); empty when it concerns none.' },
  { name: 'Automation Id', kind: 'string', description: 'That program’s id (as the host names it).' },
  { name: 'Run Id', kind: 'string', description: 'The run the event is about; empty when it concerns none.' },
  { name: 'Version', kind: 'string', description: 'The release involved; empty when none is.' },
  { name: 'Reason', kind: 'string', description: 'What happened, in words: for a failed run, why it failed.' },
  { name: 'Url', kind: 'string', description: 'A link to where a person sees it; empty where the host has no such page.' },
  { name: 'At', kind: 'date', description: 'When it happened (UTC).' },
  { name: 'Adapter', kind: 'string', description: 'For a wait that lost its record: the module its record is in. Empty on every other kind.' },
  { name: 'Edge', kind: 'string', description: 'For a wait that lost its record: the edge it waits on. For an arrival not judged: the edge it arrived on. Empty on every other kind.' },
  { name: 'Record Id', kind: 'string', description: 'For a wait that lost its record: the deleted record’s id. For an arrival not judged: the record that arrived. Empty on every other kind.' },
  { name: 'Listen', kind: 'string', description: 'For an arrival not judged: the listen that could not judge it, as the host names it. Empty on every other kind.' },
  { name: 'Delivery Id', kind: 'string', description: 'For an arrival not judged: the delivery it came in, which the host keeps for a while; empty when the host kept none. Empty on every other kind.' },
  { name: 'Arrival Id', kind: 'string', description: 'For an arrival not judged: the arrival, as the listen names it (its edge, record, identity and version). Empty on every other kind.' },
  { name: 'Attempt', kind: 'number', description: 'For an arrival not judged: 0 when it was delivered, one more for each replay that still could not judge it. 0 on every other kind.' },
];


/** Where a page of runs left off: its last run (when it settled, and its id). */
export interface RunMark {
  at: string;
  runId: string;
}

/** Where a page of stranded waits left off: its last wait. */
export interface WaitMark {
  at: string;
  waitId: string;
}

/** Where a page of releases left off: its last release. */
export interface ReleaseMark {
  at: string;
  version: string;
}

/** Where a page of unjudged arrivals left off: its last one. */
export interface UnjudgedMark {
  at: string;
  listen: string;
  arrival: string;
  /** Absent in a cursor kept before replays were attempts of their own: 0. */
  attempt?: number;
}

/** Where a page of program notices (validation issues, deprecated versions)
 *  left off: its last one, by when it was found and the program's id. */
export interface NoticeMark {
  at: string;
  automationId: string;
}

/** The program a run belongs to; null for a run no program owns. */
export interface Automation {
  id: string;
  name: string;
}

/** A run that settled failed (or paused). */
export interface SettledRun {
  runId: string;
  automation: Automation | null;
  /** The listen whose arrival started it, by its pipeline: an event about it
   *  is never that listen's. Null for a run no listen started. */
  listen: string | null;
  /** A rehearsal (a dry run): its failure is not reported. */
  rehearsal: boolean;
  reason: string;
  /** When it failed (or paused), ISO 8601. */
  at: string;
  /** Where a person opens it, when the host has such a page. */
  url?: string;
}

/** A wait parked on a record that was deleted (docs/contracts/stranded-waits.md). */
export interface StrandedWait {
  waitId: string;
  runId: string;
  automation: Automation | null;
  listen: string | null;
  /** The module its record is in, and the edge it waits on. */
  adapter: string;
  edge: string;
  /** The deleted record's id; null when the host does not know it. */
  recordId: string | null;
  /** When the host found it stranded, ISO 8601. */
  at: string;
}

/** What landed on an arrival a listen could not judge. */
export interface UnjudgedLanding {
  recordId?: string;
  recordType?: string;
  fields: Record<string, unknown>;
}

/** A listen that could not judge an arrival (its WHERE reads what the
 *  arrival's module could not read), kept once per listen, arrival and
 *  attempt. */
export interface UnjudgedArrival {
  /** The listen, by its pipeline: an event about it is never that listen's. */
  listen: string;
  /** The arrival, as the listen names it. */
  arrival: string;
  automation: Automation;
  /** The kept delivery it came in; null when the host kept none. */
  deliveryId: string | null;
  edge: string;
  /** The module it arrived from, by its adapter type; null when the host
   *  kept none. */
  adapter: string | null;
  recordId: string | null;
  /** What landed, as its module reported it; null when the host kept none.
   *  This module knows its own `Arrival Not Judged` events by it. */
  landing: UnjudgedLanding | null;
  reason: string;
  /** The run whose write caused the arrival, when one did: the event is
   *  about it, so a run the event fires continues its chain. */
  cause: string | null;
  /** When the host found it could not judge it, ISO 8601. */
  at: string;
  /** Which judging it was: 0 as it was delivered, one more for each replay
   *  of it through the listen (`listen-fire listens replay`). */
  attempt: number;
}

/** A release the host first ran under, and when. */
export interface Release {
  version: string;
  at: string;
}

/** A fact about a saved program the host found by checking it, not by running
 *  it: it does not validate under the running release (`Validation Issue`), or
 *  it is pinned to a deprecated language version (`Deprecated Version`). */
export interface ProgramNotice {
  automation: Automation;
  /** The release involved: the running release a program fails to validate
   *  under, or the deprecated version it is pinned to. */
  version: string;
  /** What to repair, or which version to move to, in words. */
  reason: string;
  /** When the host found it, ISO 8601. */
  at: string;
  /** Where a person opens the program, when the host has such a page. */
  url?: string;
}

/** The host's facts, each read a page at a time after a mark, oldest first. */
export interface SystemRecords {
  /** Runs failed after `after` and no later than `until`. */
  failedRuns(input: { after: RunMark; until: string; limit: number }): Promise<SettledRun[]>;
  /** Runs paused at their cost limit, likewise. */
  pausedRuns(input: { after: RunMark; until: string; limit: number }): Promise<SettledRun[]>;
  /** Waits stranded after `after`. */
  strandedWaits(input: { after: WaitMark; limit: number }): Promise<StrandedWait[]>;
  /** Releases first run after `after`. */
  releases(input: { after: ReleaseMark; limit: number }): Promise<Release[]>;
  /** Arrivals a listen could not judge, found after `after`. */
  unjudgedArrivals(input: { after: UnjudgedMark; limit: number }): Promise<UnjudgedArrival[]>;
  /** Saved programs found not to validate under the running release, found
   *  after `after`. A host that never checks saved programs (listen-fire
   *  refuses to serve one that does not check) supplies none, and reports no
   *  `Validation Issue`. */
  validationIssues?(input: { after: NoticeMark; limit: number }): Promise<ProgramNotice[]>;
  /** Saved programs found pinned to a deprecated language version, likewise,
   *  for `Deprecated Version`. */
  deprecatedVersions?(input: { after: NoticeMark; limit: number }): Promise<ProgramNotice[]>;
  /** The web app's base URL an event's `Url` links into; null where the host has none. */
  webBaseUrl(): Promise<string | null>;
}

type Arrival = PollEdgeAnswer['arrivals'][number];

/** How often the host polls `Events` unless lf.yaml's `pollEvery` says otherwise. */
export const SYSTEM_POLL_EVERY_SECONDS = 60;

/** A fact's time is stamped before its row commits, so a row can appear with
 *  a time already behind the mark. Reading only rows older than this keeps
 *  the mark behind every write still in flight. */
export const DEFAULT_SETTLE_SECONDS = 10;

/** Rows per kind per poll: more waits for the next poll. */
export const DEFAULT_PAGE_SIZE = 100;

/** What an embedder may set for the poll: how long a fact settles, and how many rows a poll reads of each kind. */
export interface SystemPollSettings {
  settleSeconds: number;
  pageSize: number;
}

export const DEFAULT_POLL_SETTINGS: SystemPollSettings = { settleSeconds: DEFAULT_SETTLE_SECONDS, pageSize: DEFAULT_PAGE_SIZE };

/** The lowest id, for a mark that has passed no row at its instant yet. */
const NIL_ID = '00000000-0000-0000-0000-000000000000';

/** Where the last poll stopped, per source of facts. */
export interface SystemCursor {
  failed?: RunMark;
  paused?: RunMark;
  stranded?: WaitMark;
  releases?: ReleaseMark;
  unjudged?: UnjudgedMark;
  validation?: NoticeMark;
  deprecated?: NoticeMark;
}

/** The kinds a taken filter names (`Kind == "…"`, `Kind IN [...]`); undefined
 *  for none, or for one this module cannot read (every kind is read, and the
 *  host judges the filter). */
export function kindsTaken(filter: unknown): SystemEventKind[] | undefined {
  if (typeof filter !== 'object' || filter === null) return undefined;
  const left: unknown = Reflect.get(filter, 'left');
  const right: unknown = Reflect.get(filter, 'right');
  const onKind = typeof left === 'object' && left !== null && Reflect.get(left, 'type') === 'property' && Reflect.get(left, 'propertyTypeId') === KIND_FIELD;
  const value: unknown = typeof right === 'object' && right !== null && Reflect.get(right, 'type') === 'static' ? Reflect.get(right, 'value') : undefined;
  if (Reflect.get(filter, 'type') !== 'compare' || !onKind) return undefined;
  const op: unknown = Reflect.get(filter, 'op');
  const names = op === 'eq' && typeof value === 'string' ? [value] : op === 'in' && Array.isArray(value) && value.every((v) => typeof v === 'string') ? (value as string[]) : undefined;
  return names === undefined ? undefined : SYSTEM_EVENT_KINDS.filter((kind) => names.includes(kind.name));
}

const hasMark = (cursor: object, member: string): boolean => {
  const mark: unknown = Reflect.get(cursor, member);
  return mark === undefined || (typeof mark === 'object' && mark !== null && typeof Reflect.get(mark, 'at') === 'string');
};

function isCursor(cursor: object): cursor is SystemCursor {
  return ['failed', 'paused', 'stranded', 'releases', 'unjudged', 'validation', 'deprecated'].every((member) => hasMark(cursor, member));
}

/** The cursor a host kept from the last poll: the one `systemEvents` answered, so a value of any other shape is the host's slip. */
function cursorOf(cursor: unknown): SystemCursor | undefined {
  if (cursor === undefined || cursor === null) return undefined;
  if (typeof cursor === 'object' && isCursor(cursor)) return cursor;
  throw new Error('system: the cursor is not one systemEvents answered; keep the cursor exactly as it was returned');
}

const EMPTY_FIELDS = {
  Automation: '',
  'Automation Id': '',
  'Run Id': '',
  Version: '',
  Reason: '',
  Url: '',
  Adapter: '',
  Edge: '',
  'Record Id': '',
  Listen: '',
  'Delivery Id': '',
  'Arrival Id': '',
  Attempt: 0,
} as const;

function event(input: { kind: SystemEventKind; id: string; at: string; fields: Partial<SystemEventFields>; run?: string; listen?: string | null; taken: boolean }): Arrival {
  const fields: SystemEventFields = { ...EMPTY_FIELDS, ...input.fields, 'Event Id': input.id, Kind: input.kind.name, At: input.at };
  return {
    edge: EVENTS_EDGE,
    identity: input.id,
    landing: { recordId: input.id, recordType: EVENT_TYPE, fields: { ...fields } },
    ...(input.run !== undefined ? { about: { recordType: 'Run', externalId: input.run } } : {}),
    ...(input.listen !== undefined && input.listen !== null ? { notFor: input.listen } : {}),
    ...(input.taken ? { takenApplied: true } : {}),
    occurredAt: input.at,
  };
}

function runEvent(kind: SystemEventKind, run: SettledRun, webBaseUrl: string | null, taken: boolean): Arrival {
  const activity = kind === RUN_FAILED ? 'view=activity&status=failed' : 'view=activity';
  const url = run.url ?? (webBaseUrl !== null && run.automation !== null ? `${webBaseUrl.replace(/\/$/, '')}/movements/${encodeURIComponent(run.automation.id)}?${activity}` : '');
  return event({
    kind,
    id: `${kind.id}:${run.runId}:${run.at}`,
    at: run.at,
    fields: { Automation: run.automation?.name ?? '', 'Automation Id': run.automation?.id ?? '', 'Run Id': run.runId, Reason: run.reason, Url: url },
    run: run.runId,
    listen: run.listen,
    taken,
  });
}

function waitEvent(wait: StrandedWait, taken: boolean): Arrival {
  return event({
    kind: WAIT_LOST_ITS_RECORD,
    id: `${WAIT_LOST_ITS_RECORD.id}:${wait.waitId}:${wait.at}`,
    at: wait.at,
    fields: {
      Automation: wait.automation?.name ?? '',
      'Automation Id': wait.automation?.id ?? '',
      'Run Id': wait.runId,
      Reason: `the record it waits on was deleted: nothing will arrive on ${wait.edge}`,
      Adapter: wait.adapter,
      Edge: wait.edge,
      'Record Id': wait.recordId ?? '',
    },
    run: wait.runId,
    listen: wait.listen,
    taken,
  });
}

function unjudgedEvent(unjudged: UnjudgedArrival, taken: boolean): Arrival {
  return event({
    kind: ARRIVAL_NOT_JUDGED,
    // One per listen, arrival and attempt, however often it is found: each
    // replay that still cannot judge it is reported again.
    id: `${ARRIVAL_NOT_JUDGED.id}:${unjudged.listen}:${unjudged.arrival}:${unjudged.attempt}`,
    at: unjudged.at,
    fields: {
      Automation: unjudged.automation.name,
      'Automation Id': unjudged.automation.id,
      Reason: unjudged.reason,
      Edge: unjudged.edge,
      'Record Id': unjudged.recordId ?? '',
      Listen: unjudged.listen,
      'Delivery Id': unjudged.deliveryId ?? '',
      'Arrival Id': unjudged.arrival,
      Attempt: unjudged.attempt,
    },
    ...(unjudged.cause !== null ? { run: unjudged.cause } : {}),
    listen: unjudged.listen,
    taken,
  });
}

function noticeEvent(kind: SystemEventKind, notice: ProgramNotice, taken: boolean): Arrival {
  return event({
    kind,
    // One per program, version and finding: a program found failing again at
    // a later time is reported again.
    id: `${kind.id}:${notice.automation.id}:${notice.version}:${notice.at}`,
    at: notice.at,
    fields: { Automation: notice.automation.name, 'Automation Id': notice.automation.id, Version: notice.version, Reason: notice.reason, Url: notice.url ?? '' },
    taken,
  });
}

/**
 * One poll of `Events` over the host's facts. The first poll (no cursor)
 * sets the marks and emits nothing: going live never replays what happened
 * before anyone listened. Each later one emits each new fact of the kinds
 * the listen asked for once, oldest first per kind, and sets the mark of a
 * kind the cursor has none for, emitting nothing of it.
 */
export async function systemEvents(
  records: SystemRecords,
  input: { cursor?: unknown; filter?: unknown },
  settings: SystemPollSettings = DEFAULT_POLL_SETTINGS,
  now: number = Date.now(),
): Promise<PollEdgeAnswer> {
  const taken = kindsTaken(input.filter);
  const asked = (kind: SystemEventKind) => taken === undefined || taken.includes(kind);
  const previous = cursorOf(input.cursor);
  const until = new Date(now - settings.settleSeconds * 1000).toISOString();
  const limit = settings.pageSize;
  const takenApplied = taken !== undefined;

  // A source arms where it is first asked for, whenever that is: the first
  // poll arms each of them, and a later one arms one a cursor lacks (a kind
  // this module learned after the cursor was made).
  const next: SystemCursor = { ...previous };
  if (asked(RUN_FAILED)) next.failed ??= { at: until, runId: NIL_ID };
  if (asked(RUN_PAUSED)) next.paused ??= { at: until, runId: NIL_ID };
  if (asked(WAIT_LOST_ITS_RECORD)) next.stranded ??= { at: until, waitId: NIL_ID };
  if (asked(RELEASE_APPLIED)) next.releases ??= { at: until, version: '' };
  if (asked(ARRIVAL_NOT_JUDGED)) next.unjudged ??= { at: until, listen: '', arrival: '', attempt: 0 };
  // A host that cannot read a kind (it has no such method) never arms or
  // reports it.
  if (asked(VALIDATION_ISSUE) && records.validationIssues !== undefined) next.validation ??= { at: until, automationId: '' };
  if (asked(DEPRECATED_VERSION) && records.deprecatedVersions !== undefined) next.deprecated ??= { at: until, automationId: '' };
  if (previous === undefined) return { arrivals: [], cursor: next };

  const arrivals: Arrival[] = [];
  const webBaseUrl = asked(RUN_FAILED) || asked(RUN_PAUSED) ? await records.webBaseUrl() : null;
  const settledKinds = [
    [RUN_FAILED, 'failed', records.failedRuns.bind(records)],
    [RUN_PAUSED, 'paused', records.pausedRuns.bind(records)],
  ] as const;
  for (const [kind, member, read] of settledKinds) {
    const mark = previous[member];
    if (!asked(kind) || mark === undefined) continue;
    const runs = await read({ after: mark, until, limit });
    const last = runs.at(-1);
    if (last !== undefined) next[member] = { at: last.at, runId: last.runId };
    // A run no program owns, or a rehearsal: the mark passes it, nothing is said.
    for (const run of runs) if (run.automation !== null && !run.rehearsal) arrivals.push(runEvent(kind, run, webBaseUrl, takenApplied));
  }
  if (asked(WAIT_LOST_ITS_RECORD) && previous.stranded !== undefined) {
    // Stranded waits are read without an upper bound; one inside the settle
    // window waits for the next poll, and so does every one after it.
    const waits = await records.strandedWaits({ after: previous.stranded, limit });
    const settled = waits.slice(0, firstPast(waits, until));
    const last = settled.at(-1);
    if (last !== undefined) next.stranded = { at: last.at, waitId: last.waitId };
    for (const wait of settled) arrivals.push(waitEvent(wait, takenApplied));
  }
  if (asked(RELEASE_APPLIED) && previous.releases !== undefined) {
    const releases = await records.releases({ after: previous.releases, limit });
    const settled = releases.slice(0, firstPast(releases, until));
    const last = settled.at(-1);
    if (last !== undefined) next.releases = { at: last.at, version: last.version };
    for (const release of settled) {
      arrivals.push(event({ kind: RELEASE_APPLIED, id: `${RELEASE_APPLIED.id}:${release.version}`, at: release.at, fields: { Version: release.version, Reason: `release ${release.version} is running` }, taken: takenApplied }));
    }
  }
  if (asked(ARRIVAL_NOT_JUDGED) && previous.unjudged !== undefined) {
    const unjudged = await records.unjudgedArrivals({ after: previous.unjudged, limit });
    const settled = unjudged.slice(0, firstPast(unjudged, until));
    const last = settled.at(-1);
    if (last !== undefined) next.unjudged = { at: last.at, listen: last.listen, arrival: last.arrival, attempt: last.attempt };
    for (const one of settled) {
      if (isUnjudgedReport(one)) {
        console.warn(`system: ${one.automation.id} could not judge the Arrival Not Judged event ${one.recordId ?? ''} (${one.reason}); not reported, so no listen is told of another's report about it`);
        continue;
      }
      arrivals.push(unjudgedEvent(one, takenApplied));
    }
  }
  const noticeKinds = [
    [VALIDATION_ISSUE, 'validation', records.validationIssues?.bind(records)],
    [DEPRECATED_VERSION, 'deprecated', records.deprecatedVersions?.bind(records)],
  ] as const;
  for (const [kind, member, read] of noticeKinds) {
    const mark = previous[member];
    if (!asked(kind) || read === undefined || mark === undefined) continue;
    const notices = await read({ after: mark, limit });
    const settled = notices.slice(0, firstPast(notices, until));
    const last = settled.at(-1);
    if (last !== undefined) next[member] = { at: last.at, automationId: last.automation.id };
    for (const notice of settled) arrivals.push(noticeEvent(kind, notice, takenApplied));
  }
  return { arrivals, cursor: next };
}

/** Whether the arrival a listen could not judge is itself one of this
 *  module's `Arrival Not Judged` events: it landed on this module's `Events`
 *  with that `Kind`. It is never reported in turn: two listens on `Events`
 *  that cannot judge such events would report each other's without end, once
 *  a poll, and no run would ever start for the loop breaker to count. */
function isUnjudgedReport(unjudged: UnjudgedArrival): boolean {
  return unjudged.adapter === SYSTEM_ADAPTER_TYPE && unjudged.edge === EVENTS_EDGE && unjudged.landing?.fields[KIND_FIELD] === ARRIVAL_NOT_JUDGED.name;
}

/** The index of the first row past `until`, else the length. */
function firstPast(rows: ReadonlyArray<{ at: string }>, until: string): number {
  const at = rows.findIndex((row) => Date.parse(row.at) > Date.parse(until));
  return at < 0 ? rows.length : at;
}

/** The unit's manifest: what the catalog and the checker read about it. */
export const SYSTEM_MANIFEST: AdapterManifest = {
  adapterType: SYSTEM_ADAPTER_TYPE,
  displayName: 'System',
  description:
    'The host running the program, as a source: a run failed or paused, a wait lost its record, a release was applied. It is in scope in every file with no import and no connect, and needs no credentials. Which kinds of event arrive depends on the host: it reports a kind only if it supplies the facts for it.',
  authoringHints:
    'Every event arrives on `Events`; narrow it by `Kind` (`system-[e:Events WHERE e.Kind == "Run Failed"]->`). Every event carries `Automation`, `Automation Id`, `Run Id`, `Version`, `Reason`, `Url` and `At`. A program is never told about its own listen’s failures. A kind the host does not report never arrives, so a listen on it stays quiet.',
  triggerExpectation:
    'Fires on the host’s own events, which it polls: a run of another program ending failed (never a rehearsal), a run paused, a wait whose record was deleted, a listen that could not judge an arrival, a release first run, a saved program with a validation issue or a deprecated language version. The host reports the kinds it has facts for. The first poll sets the mark and emits nothing, so going live never replays past events.',
  supportedTriggers: ['poll'],
  methods: ['listEntryPoints', 'describe', 'getFieldValue'],
  // A 0.12 `listen to system { events: ["Run Failed", "Run Paused"] }` is
  // `listen to system-[e:Events WHERE e.Kind IN ["Run Failed", "Run Paused"]]->`
  // (`listen-fire upgrade`); one naming no events heard `Run Failed`.
  listenSettingsBecome: {
    path: [EVENTS_EDGE],
    aliases: ['e'],
    paramFrom: DEFAULT_KIND.name,
    keys: { events: { hop: 0, field: KIND_FIELD, op: 'in', absent: DEFAULT_KIND.name } },
  },
  vocabulary: {
    icon: { d: 'M3 12 H8 L10 7 L14 17 L16 12 H21', fill: false },
    eventPhrase: { default: [{ template: 'When something happens to another program' }] },
  },
};

/** The one record shape every kind lands on. */
export const EVENT_DESCRIPTOR: SchemaTypeDescriptor = {
  typeId: EVENT_TYPE,
  displayName: EVENT_TYPE,
  description: 'Something that happened to the host’s runs, waits or releases. `Kind` says which.',
  fields: SYSTEM_EVENT_FIELDS.map((field) => ({
    fieldId: field.name,
    displayName: field.name,
    kind: field.kind,
    writable: false,
    required: true,
    description: field.description,
    ...(field.name === KIND_FIELD ? { enumValues: SYSTEM_EVENT_KINDS.map((kind) => kind.name), capability: { filterOperators: ['eq', 'in'] } } : {}),
  })),
  references: [],
};

/** The unit's one edge: listened to, never read or written. */
export const EVENTS_ENTRY: SchemaEntryPoint = {
  typeId: EVENT_TYPE,
  displayName: EVENT_TYPE,
  collectionName: EVENTS_EDGE,
  readable: false,
  writable: false,
  listenable: true,
  delivery: 'polled',
  pollEverySeconds: SYSTEM_POLL_EVERY_SECONDS,
  cursor: true,
  identity: 'Event Id',
  // Each event about a run says so (`about` the host's `Run`): the host's
  // loop breaker continues that run's chain.
  attributes: true,
  capability: { filter: 'native', supportsLimit: false },
};

/** The unit's adapter: its one edge, its one type, and an event's fields read off its landing. */
export function systemAdapter(): Adapter {
  return {
    adapterType: SYSTEM_ADAPTER_TYPE,
    supportedTriggers: ['poll'],
    runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
    listEntryPoints: async () => [EVENTS_ENTRY],
    describe: async (typeRef) => (typeRef === EVENT_TYPE ? EVENT_DESCRIPTOR : null),
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async ({ position, fieldId }) => {
      const data: unknown = position.identity.data;
      return data !== null && typeof data === 'object' ? (Reflect.get(data, fieldId) ?? null) : null;
    },
    getRelated: async () => [],
    createRecord: async () => {
      throw new Error('the system unit is not written to');
    },
    updateRecord: async () => ({ notFound: true }),
    deleteRecord: async () => {
      throw new Error('the system unit is not written to');
    },
  };
}
