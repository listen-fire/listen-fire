// What one call to a module may do with files, decided by the call's method and where it is made,
// as module state is (`state_lending.ts`). The table and the texts are those of
// `crates/lf/src/files_lending.rs`: a sibling of the state table, with a row for every method, so a
// method added to the protocol has no row until it is placed here and the compiler asks for one.

import type { FileRef, MethodName } from 'engine-contracts';
import { DOCUMENT_STORE_OWNER, isPlainObject } from 'engine-contracts';

import type { FileLimits } from './file_limits';
import type { ModuleFileStore } from './file_store';
import type { CallOrigin } from './state_lending';

export type FilesUse = 'nothing' | 'lent';

export const FILES_USE: Readonly<Record<MethodName, FilesUse>> = {
  resolveEntity: 'lent',
  getFieldValue: 'lent',
  getRelated: 'lent',
  iterateRelated: 'lent',
  iterateRelatedPage: 'lent',
  readRecord: 'lent',
  createRecord: 'lent',
  updateRecord: 'lent',
  deleteRecord: 'lent',
  linkRecords: 'lent',
  unlinkRecords: 'lent',
  invokeFieldFunction: 'lent',
  invokePlugin: 'lent',
  resolveFileRef: 'lent',
  listEntryPoints: 'nothing',
  describe: 'nothing',
  edgesFrom: 'nothing',
  listEventTypes: 'nothing',
  describeOpaqueId: 'nothing',
  translateFilter: 'nothing',
  getDedupRules: 'nothing',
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
const USE_BY_NAME = new Map<string, FilesUse>(Object.entries(FILES_USE));

export type FilesLending =
  | { kind: 'refused'; why: string }
  | {
      kind: 'lent';
      store: ModuleFileStore;
      tenant: string;
      /** The file values the call may read besides those it stores: the ones in its arguments. */
      readable: readonly unknown[];
      limits: FileLimits;
    };

function notLent(method: string): FilesLending {
  return { kind: 'refused', why: `files are not lent to a "${method}" call` };
}

export function filesLendingFor(input: {
  method: string;
  origin: CallOrigin | undefined;
  tenant: string;
  /** The call's params exactly as the envelope carries them. */
  params: unknown;
  /** Absent: the host was given none. */
  store: ModuleFileStore | undefined;
  limits: FileLimits;
}): FilesLending {
  const { method, origin, tenant, params, store, limits } = input;
  // The row comes before the origin, as in Rust: a method lent nothing is refused as that whether or not anyone said where it is made.
  if ((USE_BY_NAME.get(method) ?? 'nothing') === 'nothing') return notLent(method);
  if (origin === undefined) return { kind: 'refused', why: `this host did not say where the "${method}" call is made, so it lends no files` };
  switch (origin.kind) {
    case 'arrival':
      return { kind: 'refused', why: 'files are not lent while an arrival is judged' };
    case 'command':
      return notLent(method);
    case 'run':
      if (store === undefined) return { kind: 'refused', why: 'this host was given no file store (fileStore)' };
      return { kind: 'lent', store, tenant, readable: fileValues(params), limits };
    default:
      return origin satisfies never;
  }
}

export function isFileRef(value: unknown): value is FileRef {
  return isPlainObject(value) && value['__brand'] === 'FileRef';
}

/**
 * The file values in a call's params, each as the module receives it: a file anywhere in a list or a
 * record counts, and a file's id alone is not a file value. The walk is over the JSON the envelope
 * carries, so the handle's whole value comparison finds what the module sends back. What bounds a
 * read is the tenant, which the store checks on every open, not the run that stored the file: a
 * value shaped as a file is a file wherever it is, and one run's file may be sent on by a later run.
 */
export function fileValues(params: unknown): unknown[] {
  const found: unknown[] = [];
  collect(JSON.parse(JSON.stringify(params ?? null)), found);
  return found;
}

function collect(value: unknown, found: unknown[]): void {
  if (Array.isArray(value)) {
    for (const item of value) collect(item, found);
  } else if (isFileRef(value)) {
    found.push(value);
  } else if (isPlainObject(value)) {
    for (const member of Object.values(value)) collect(member, found);
  }
}

/** Whether two JSON values are the same value, as Rust's `Value` equality says: object members in any order. */
export function sameJson(a: unknown, b: unknown): boolean {
  if (a === b) return true;
  if (Array.isArray(a)) return Array.isArray(b) && a.length === b.length && a.every((item, at) => sameJson(item, b[at]));
  if (isPlainObject(a) && isPlainObject(b)) {
    const keys = Object.keys(a);
    return keys.length === Object.keys(b).length && keys.every((key) => Object.hasOwn(b, key) && sameJson(a[key], b[key]));
  }
  return false;
}

/** Where a file's bytes live, as `file_ref::owner_of` reads it: a source in either of the document store's spellings, or an adapter's. */
export type FileOwner = { kind: 'document'; objectUri: string } | { kind: 'adapter'; adapterType: string };

export function ownerOf(file: unknown): FileOwner | undefined {
  const source = isPlainObject(file) ? file['source'] : undefined;
  if (!isPlainObject(source)) return undefined;
  if (source['store'] !== undefined) return typeof source['objectUri'] === 'string' ? { kind: 'document', objectUri: source['objectUri'] } : undefined;
  const handle = source['handle'];
  if (typeof handle !== 'string') return undefined;
  if (source['ownerAdapterType'] !== undefined) {
    const owner = source['ownerAdapterType'];
    if (typeof owner !== 'string') return undefined;
    return owner === DOCUMENT_STORE_OWNER ? { kind: 'document', objectUri: handle } : { kind: 'adapter', adapterType: owner };
  }
  return typeof source['adapterType'] === 'string' ? { kind: 'adapter', adapterType: source['adapterType'] } : undefined;
}
