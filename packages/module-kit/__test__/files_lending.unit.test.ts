// What one call to a module may do with files, decided by the call's method and where it is made:
// the rows are those of crates/lf/src/files_lending.rs (`files_use`), pinned here by hand.

import type { MethodName } from 'engine-contracts';

import { FILES_USE, filesLendingFor } from '../files_lending';
import { DEFAULT_FILE_LIMITS } from '../file_limits';
import { memoryFileStore } from '../file_store';

const LENT: readonly MethodName[] = [
  'resolveEntity',
  'getFieldValue',
  'getRelated',
  'iterateRelated',
  'iterateRelatedPage',
  'readRecord',
  'createRecord',
  'updateRecord',
  'deleteRecord',
  'linkRecords',
  'unlinkRecords',
  'invokeFieldFunction',
  'invokePlugin',
  'resolveFileRef',
];
const NOTHING: readonly MethodName[] = [
  'listEntryPoints',
  'describe',
  'edgesFrom',
  'listEventTypes',
  'describeOpaqueId',
  'translateFilter',
  'getDedupRules',
  'checkInbound',
  'preprocessInbound',
  'awaitKeys',
  'refreshCredential',
  'manifest',
  'ensureEventSubscription',
  'removeEventSubscription',
  'refreshEventSubscription',
  'poll',
  'runPeriodic',
];

const store = memoryFileStore();
const base = { tenant: 't', params: {}, store, limits: DEFAULT_FILE_LIMITS };
const inRun = { kind: 'run', runId: 'r1' } as const;

describe('which methods are lent files', () => {
  it.each(LENT.map((method) => [method]))('%s is lent files', (method) => {
    expect(FILES_USE[method]).toBe('lent');
  });
  it.each(NOTHING.map((method) => [method]))('%s is lent none', (method) => {
    expect(FILES_USE[method]).toBe('nothing');
  });
  it('names every method the protocol has, and no other', () => {
    expect(Object.keys(FILES_USE).sort()).toEqual([...LENT, ...NOTHING].sort());
  });
});

describe('what a call is lent', () => {
  it('files are not lent while an arrival is judged', () => {
    expect(filesLendingFor({ ...base, method: 'readRecord', origin: { kind: 'arrival' } })).toEqual({ kind: 'refused', why: 'files are not lent while an arrival is judged' });
  });

  it('a command is lent none', () => {
    expect(filesLendingFor({ ...base, method: 'readRecord', origin: { kind: 'command' } })).toEqual({ kind: 'refused', why: 'files are not lent to a "readRecord" call' });
  });

  it('a call with no origin is lent none', () => {
    expect(filesLendingFor({ ...base, method: 'readRecord', origin: undefined })).toEqual({
      kind: 'refused',
      why: 'this host did not say where the "readRecord" call is made, so it lends no files',
    });
  });

  it('a method the table lends none is refused as that, whoever says where it is made', () => {
    expect(filesLendingFor({ ...base, method: 'describe', origin: inRun })).toEqual({ kind: 'refused', why: 'files are not lent to a "describe" call' });
    expect(filesLendingFor({ ...base, method: 'describe', origin: undefined })).toEqual({ kind: 'refused', why: 'files are not lent to a "describe" call' });
  });

  it('a method the protocol does not have is lent none', () => {
    expect(filesLendingFor({ ...base, method: 'constructor', origin: inRun })).toEqual({ kind: 'refused', why: 'files are not lent to a "constructor" call' });
  });

  it('a call in a run is lent the store, its tenant and its limits', () => {
    const lent = filesLendingFor({ ...base, method: 'createRecord', origin: inRun });
    expect(lent).toEqual({ kind: 'lent', store, tenant: 't', readable: [], limits: DEFAULT_FILE_LIMITS });
  });

  it('a host with no store lends none', () => {
    expect(filesLendingFor({ ...base, store: undefined, method: 'createRecord', origin: inRun })).toEqual({
      kind: 'refused',
      why: 'this host was given no file store (fileStore)',
    });
  });

  it('readable values are every FileRef in the params', () => {
    const one = { __brand: 'FileRef', name: 'a.txt', source: { store: 'document', objectUri: 'memory:t/1' } };
    const two = { __brand: 'FileRef', name: 'b.txt' };
    const three = { __brand: 'FileRef', name: 'c.txt' };
    const params = { fields: { Attachment: one, Many: [two, { deeper: { file: three } }], Plain: { name: 'd.txt' }, Text: 'x' } };
    const lent = filesLendingFor({ ...base, params, method: 'createRecord', origin: inRun });
    expect(lent.kind === 'lent' ? lent.readable : undefined).toEqual([one, two, three]);
  });

  it('a file id alone is not a file value', () => {
    const lent = filesLendingFor({ ...base, params: { fileId: 'f1', file: { id: 'f1' } }, method: 'createRecord', origin: inRun });
    expect(lent.kind === 'lent' ? lent.readable : undefined).toEqual([]);
  });
});
