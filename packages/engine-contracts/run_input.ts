// What each entry into the engine is handed, as data: a first firing, a
// resume and a race settlement. The engine is handed a host
// beside it (`EngineHost`), which is not data and so not here.

import type { CatalogSnapshot, LanguageVersion } from 'movement-lang';

import type { TriggerEvent } from './event';
import type { AnyParkedScopeState } from './park_state';
import type { TenantId } from './tenant';

/** A value with no connection or file in it: what JSON holds. */
export type PlainArgument = null | boolean | number | string | PlainArgument[] | { [key: string]: PlainArgument };

/** The descriptor a park writes of a plain value (`park_state.ts`). */
export type FireArgument = { kind: 'value'; value: PlainArgument };

/** The argument a function's parameter binds from a plain value, so a product
 *  passes `args: [argumentOf(100), argumentOf('PLN')]` and builds no
 *  descriptor by hand. A connection or a file keeps its park descriptor. */
export function argumentOf(value: PlainArgument): FireArgument {
  return { kind: 'value', value };
}

export interface RunInput {
  /** The movement program text (`.mvt` source). */
  source: string;
  /**
   * The language version the movement is pinned to — the run compiles and
   * executes under it, it is the segment's pin (`RunContext.languageVersion`),
   * and every adapter answers under it (the host segment opened with it). Absent ⇒
   * the current version. A version this release does not support is refused
   * (MOVENG_LANGUAGE_VERSION), never run as the current one.
   */
  languageVersion?: LanguageVersion;
  /** Which movement to run; optional when the program declares exactly one. */
  movementName?: string;
  /** The triggering event — the movement parameter's position. A run
   *  started from `args` reads none. */
  event: TriggerEvent;
  /**
   * A run a `fire` started, rather than an event: the arguments its
   * function's parameters bind, in their declared order, each the descriptor
   * a park writes of a value (park-state.md), kept as a park state is (a
   * file as its descriptor; the shim makes it in each entry's file table).
   * Passed on every entry of the run, as `event` is. Absent ⇒ the
   * run is started by `event`, whose function takes exactly one parameter.
   * (The Rust engine.) Typed as a park state's values are: hosts keep and
   * forward them and never read them. `argumentOf` makes the one for a plain
   * value.
   */
  args?: unknown[];
  /** The tenant the run is for: every segment it opens is opened for it. */
  teamId: TenantId;
  /**
   * When this run FIRED — the instant every clock read in it answers from
   * (`@current_date`, `@current_timestamp`, `DATE.TODAY(zone)`). The host
   * passes the run row's `started_at`, which a resume reads back unchanged, so
   * a run that parks for a day still computes the window it started with.
   *
   * An ISO 8601 instant. Absent ⇒ the engine asks the host's `clock.now` once
   * as the segment opens and pins that: still one instant for the segment,
   * just not one that survives a park. Every path that can park supplies it.
   */
  firedAt?: string;
  /**
   * What the run draws at random from (`Number.random`, `List.shuffle`,
   * `List.sample`): a whole number from 0 to 2^53 - 1. The host keeps it with
   * the run and passes it to every segment, as it does `firedAt`; a parked
   * run draws from the seed its park state holds, whatever is passed here.
   * Absent ⇒ the engine asks the host's `ids.mint` for one id as the segment
   * opens and makes the seed from it, as it asks `clock.now` for a missing
   * `firedAt`: one seed for the segment, which the run's trace shows on each
   * draw.
   */
  seed?: number;
  /**
   * The most the run may spend on priced work (model calls, paid services,
   * priced plugins), in microdollars — the run host reads its deployment's cap
   * once and hands it over as data. Absent ⇒ no cap.
   */
  costCapMicrodollars?: number;
  /**
   * What this run spent in its EARLIER segments, in microdollars — the host
   * reads it back off the run's record when it resumes a parked run, so the
   * cost cap holds across every park. Absent ⇒ a fresh run, which has spent
   * nothing.
   */
  priorSpentMicrodollars?: number;
  /**
   * What the run had spent when it was last resumed from a limit pause — the
   * cost cap counts only what it spent after this (resuming a run paused at
   * its cap resets its usage). Absent ⇒ never resumed from one: the cap
   * counts everything.
   */
  capBaselineMicrodollars?: number;
  /**
   * The run is PAUSED at a limit (its cost cap) and this segment was woken by
   * an ordinary event for one of its branches — an answer, a reply, a timer.
   * The pause holds: the woken branch takes its event (binds the answer, steps
   * past the sleep) and then suspends before its next statement, like every
   * other branch of a paused run, until the run itself is resumed.
   */
  limitPaused?: boolean;
  /** The checker's catalog (adapters / credentials / instance schemas), as
   *  data built for this firing — the engine never holds a live catalog. */
  catalog: CatalogSnapshot;
  /** The run this is (the host's trigger-run id), named on the engine's log
   *  lines. Absent ⇒ the lines carry none (a test run, a script). */
  runId?: string;
  /** Rehearse every target: each is resolved `dryRun`, so the host captures
   *  its writes (into the host's write sink) rather than performing them. */
  dryRun?: boolean;
  /** The caller reads what the function returned: the result then carries
   *  `returned`, or `returnedUnwritable` saying why it has none. Absent ⇒
   *  not asked: the engine is asked for nothing of it, and the result is as
   *  it was before `returned` existed. (The Rust engine.) */
  readsReturned?: boolean;
  /**
   * Where to suspend the run's flows, by address: just before a statement, or
   * just before the k-th call a statement makes (an address ending in that
   * call's `c k` step). The first flow to reach a listed address parks there,
   * once for the segment, to re-run the statement on resume. The cost cap needs none of this —
   * the engine suspends on its own ledger; it is for a host that wants a run
   * paused at a known point. Absent ⇒ nowhere.
   */
  suspendAt?: readonly string[];
  /**
   * Imported credential name → its credential id, as the run host read them
   * with the catalog snapshot. Ids never go into the snapshot itself. A name absent
   * here ⇒ the instance is constructed with no credential.
   */
  credentialIds?: Readonly<Record<string, string>>;
  /** What each segment of the run may consume (docs/contracts/run-limits.md).
   *  Absent ⇒ the engine's defaults. (The Rust engine.) */
  limits?: SegmentLimits;
  /** How long each segment may take, waits on the host included, in whole
   *  seconds. The host keeps it, not the engine: past it, the requests already
   *  at the host finish, nothing more is served, and the segment fails with
   *  MOVENG_LIMIT_WALL_CLOCK. Absent ⇒ the deployment's
   *  MOVEMENT_MAX_SEGMENT_SECONDS, else 900. */
  maxSegmentSeconds?: number;
  /** The arrival log's mark where the delivery that started the run was kept
   *  (`park.waits.mark`): the trigger's record waits on what arrived after
   *  it. Absent ⇒ the engine asks for the mark as the record enters the run.
   *  (The Rust engine; host families version 2.) */
  triggerMark?: number;
  /** What the run's trace records beyond today's (docs/contracts/run-trace.md),
   *  passed on every entry of the run. Absent ⇒ the trace exactly as it was
   *  before recording existed. (The Rust engine.) */
  recording?: Recording;
  /** When the run's trace reaches the host (docs/contracts/run-trace.md, "The
   *  hand-over"), passed on every entry of the run. Absent ⇒ `held`.
   *  (The Rust engine.) */
  traceHandOver?: TraceHandOver;
  /** Held, the most trace entries the engine keeps before it hands them over
   *  anyway, a whole number from 1. Absent ⇒ 256. (The Rust engine.) */
  maxHeldTraceEntries?: number;
}

/** When a run's trace reaches the host: `held` keeps what each statement
 *  traced and hands it over in one `trace.append` just before the engine's
 *  next other request, as the segment ends, or once `maxHeldTraceEntries`
 *  are kept; `eachStatement` hands it over after each statement, for a host
 *  that shows the trace while the run goes. Any other value is declined. */
export type TraceHandOver = 'held' | 'eachStatement';

/** How much a run's trace records (docs/contracts/run-trace.md): `none` keeps
 *  today's kinds without the members that carry the event's or a connected
 *  system's data; `places` adds each step's file, line and address and the
 *  kinds a debugger steps through; `values` adds what each step set or saw,
 *  capped, and keeps today's members. */
export type RecordingLevel = 'none' | 'places' | 'values';

/** A host's recording option: the level, and the caps on recorded values
 *  (each defaulting to `RECORDING_DEFAULTS`). */
export interface Recording {
  level: RecordingLevel;
  /** A text is cut at this many UTF-16 units. */
  maxTextChars?: number;
  /** A list keeps this many of its first items. */
  maxListItems?: number;
  /** A fan-out body records this many of its first iterations. */
  maxIterations?: number;
  /** The run's recorded values stop at this many bytes of their JSON. */
  maxValueBytes?: number;
}

/** The caps a recording option leaves out. No level: an absent option is
 *  today's trace, not a level. */
export const RECORDING_DEFAULTS = {
  maxTextChars: 2000,
  maxListItems: 20,
  maxIterations: 20,
  maxValueBytes: 262_144,
} as const satisfies Omit<Required<Recording>, 'level'>;

/** A segment's limits, each a whole positive number; an absent one is the
 *  engine's default (docs/contracts/run-limits.md). */
export interface SegmentLimits {
  /** Statements run plus expressions evaluated. Default 10,000,000. */
  maxSteps?: number;
  /** One text's size, in UTF-8 bytes. Default 16 MiB. */
  maxTextBytes?: number;
  /** One list's members, or one map's keys. Default 1,000,000. */
  maxCollectionItems?: number;
  /** The segment's result, as JSON text. Default 64 MiB. */
  maxResultBytes?: number;
}

export interface ResumeInput extends RunInput {
  /** The parked leaf's state, as the host's park sink stored it. With the
   *  re-parsed pinned source it rebuilds the leaf's scopes. */
  state: AnyParkedScopeState;
  /** What to bind at the leaf's binding name on a step-past resume: a JSON
   *  scalar, or a curated row set `{ __correct: { type, rows } }`. Ignored
   *  under `reenter`. */
  answer?: unknown;
  /**
   * How the resume treats the parked statement:
   *
   *   - false / absent (STEP PAST): the statement is done. The resume binds
   *     `answer` (when given) and continues with the statement after it — a
   *     timer `sleep`, or a statement whose answer the host was given.
   *   - true (RE-ENTER): the statement runs again — an `await` re-checks its
   *     edge live, an `until` timer re-tests its condition, a limit suspension
   *     re-runs its statement, replaying the calls it had finished. No answer
   *     is bound.
   */
  reenter?: boolean;
  /** Batch mode: a host that resumes every resolvable leaf of a run in one
   *  pass sets this, so a race branch that completes is listed in the
   *  result's `deferredRaceFrames` instead of settling inline; the host then
   *  settles each listed frame once, with every winner. */
  deferRaceSettlement?: boolean;
  /**
   * The engine that ran the run's last segment, as the host recorded it on
   * the run (`trigger_run.engine`): the engine that parked it. Under
   * `MOVEMENT_ENGINE=by-version` the resume goes back to it, whatever the
   * emergency switch says now — a run's engine, like its pin, never moves
   * mid-run. Absent ⇒ unknown: the resume is routed by the run's pin, as a
   * new run is. A forced `MOVEMENT_ENGINE` ignores it.
   */
  parkedOnEngine?: 'ts' | 'rust';
}

/** A race settlement under batch resume: any completed branch's state from
 *  the pass, and the race frame to settle (one of the pass's
 *  `deferredRaceFrames`). */
export interface SettleRaceInput extends ResumeInput {
  frameAddress: string;
}
