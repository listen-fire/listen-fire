// What one call to a module may do with its module state, decided by the
// call's method, where it is made and the credential it carries. The table and
// the order of the decisions are those of `crates/lf/src/state_lending.rs`, and
// `__test__/fixtures/state_lending_cases.json` is read by both, so a case the
// two share cannot differ.

import { AsyncLocalStorage } from 'node:async_hooks';

import type { MethodName } from 'engine-contracts';

import type { FilesLending } from './files_lending';
import type { ModuleStateCalls, StateAt } from './module_state';

/** Where a call is made: inside a run (by its row), while an arrival is judged,
 *  or by a command outside a run. */
export type CallOrigin = { kind: 'run'; runId: string } | { kind: 'arrival' } | { kind: 'command' };

const origins = new AsyncLocalStorage<CallOrigin>();

/** The types hold an origin right at compile time; a value that reaches here from
 *  plain JavaScript or from text is held to the same shape, and refused if it is not. */
function checkedOrigin(origin: CallOrigin): CallOrigin {
  switch (origin.kind) {
    case 'run':
      if (typeof origin.runId !== 'string') throw new Error('a run origin names its run: {"kind":"run","runId":"…"}');
      return origin;
    case 'arrival':
    case 'command':
      return origin;
    default:
      origin satisfies never;
      throw new Error(`a call origin's kind is "run", "arrival" or "command"; this one is ${JSON.stringify(origin)}`);
  }
}

/** Runs `call` with `origin` as where its calls are made, for everything it starts and awaits. */
export function inCallOrigin<T>(origin: CallOrigin, call: () => T): T {
  return origins.run(checkedOrigin(origin), call);
}

export function currentCallOrigin(): CallOrigin | undefined {
  return origins.getStore();
}

export { STATE_ID_FIELD } from './define';

export type StateUse = 'nothing' | 'read' | 'readWrite';

/** A method added to the protocol has no row until it is placed here: the
 *  compiler asks for one. */
export const STATE_USE: Readonly<Record<MethodName, StateUse>> = {
  resolveEntity: 'readWrite',
  getFieldValue: 'readWrite',
  getRelated: 'readWrite',
  iterateRelated: 'readWrite',
  iterateRelatedPage: 'readWrite',
  readRecord: 'readWrite',
  createRecord: 'readWrite',
  updateRecord: 'readWrite',
  deleteRecord: 'readWrite',
  linkRecords: 'readWrite',
  unlinkRecords: 'readWrite',
  invokeFieldFunction: 'readWrite',
  invokePlugin: 'readWrite',
  resolveFileRef: 'readWrite',
  listEntryPoints: 'read',
  describe: 'read',
  edgesFrom: 'read',
  listEventTypes: 'read',
  describeOpaqueId: 'read',
  translateFilter: 'read',
  getDedupRules: 'read',
  checkInbound: 'nothing',
  preprocessInbound: 'nothing',
  awaitKeys: 'nothing',
  refreshCredential: 'nothing',
  manifest: 'nothing',
  ensureEventSubscription: 'nothing',
  removeEventSubscription: 'nothing',
  refreshEventSubscription: 'nothing',
  poll: 'nothing',
  runPeriodic: 'nothing',
};

// A Map, so a name an object inherits (`constructor`) is not a method.
const USE_BY_NAME = new Map<string, StateUse>(Object.entries(STATE_USE));

export function stateUse(method: string): StateUse {
  return USE_BY_NAME.get(method) ?? 'nothing';
}

export interface StatePlace {
  store: ModuleStateCalls;
  at: StateAt;
}

export type StateAccess =
  | { kind: 'refused'; why: string }
  | { kind: 'read'; place: StatePlace; writesRefused: string }
  | { kind: 'readWrite'; place: StatePlace };

export interface Lending {
  state: StateAccess;
  /** What the call may do with files. Absent: the call is lent none. */
  files?: FilesLending;
  /** The run the call is made in, if it is made in one. */
  run: string | undefined;
}

export function refusing(why: string): Lending {
  return { state: { kind: 'refused', why }, run: undefined };
}

export interface LendingFor {
  method: string;
  origin: CallOrigin | undefined;
  credential: { name: string; stateId: string | undefined } | undefined;
  /** Absent: the host lends no store. `store` is the embedder's, wrapped by limitedModuleState. */
  place: { store: ModuleStateCalls; tenant: string; module: string } | undefined;
}

export function lendingFor(lending: LendingFor): Lending {
  const { method, origin, credential, place } = lending;
  const run = origin?.kind === 'run' ? origin.runId : undefined;
  const refused = (why: string): Lending => ({ state: { kind: 'refused', why }, run });
  const use = stateUse(method);
  // The row comes before the origin, as in Rust: a method lent nothing is
  // refused as that whether or not anyone said where it is made.
  if (use === 'nothing') return refused(`module state is not lent to a "${method}" call`);
  if (origin === undefined) return refused(`this host did not say where the "${method}" call is made, so it lends no module state`);
  const writes = (() => {
    switch (origin.kind) {
      case 'arrival':
        return undefined;
      case 'command':
        return false;
      case 'run':
        return use === 'readWrite';
      default:
        origin satisfies never;
        return 'unknown' as const;
    }
  })();
  if (writes === 'unknown') return refused(`this host did not say where the "${method}" call is made, so it lends no module state`);
  if (writes === undefined) return refused('module state is not lent while an arrival is judged');
  if (credential === undefined) return refused('this call carries no credential, so it has no module state');
  if (credential.stateId === undefined || credential.stateId === '') {
    return refused(`credential "${credential.name}" has no state id, so it keeps no module state: the host that keeps the credential gives it one, in its field lf_state_id`);
  }
  if (place === undefined) return refused('this host keeps no module state');
  const bound: StatePlace = { store: place.store, at: { tenant: place.tenant, stateId: credential.stateId, module: place.module } };
  if (writes) return { state: { kind: 'readWrite', place: bound }, run };
  return { state: { kind: 'read', place: bound, writesRefused: `module state is read only in a "${method}" call` }, run };
}
