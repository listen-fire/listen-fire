// What a failed adapter call hands the engine: the module's code, and, when a
// module refused a write with a kind, that refusal in one shape. A module
// running in process and the same module over the wire hand the same detail.

import { WriteMayHaveAppliedError, WriteNotAppliedError, WriteRefusedError } from 'module-kit';
import { errorAnswer } from 'module-kit/adapter_protocol';
import { RemoteProtocolError } from '../../protocol/client';
import { adapterErrorOf } from '../adapter_table';

const refused = () => new WriteRefusedError({ kind: 'LegalHold', message: 'Held for case C-7', fields: { caseId: 'C-7' } });

/** What the host hands the engine when `thrown` is thrown in process. */
const inProcess = (thrown: unknown) => adapterErrorOf(thrown);

/** What it hands when the same module answered over the wire. */
function overTheWire(thrown: unknown) {
  const answer = errorAnswer('updateRecord', thrown);
  if (answer.ok) throw new Error('the kit answered a throw as a success');
  return adapterErrorOf(new RemoteProtocolError(answer.error, 'updateRecord'));
}

test('a refusal on a remote answer reaches the engine with the code, the kind, the module sentence and the fields', () => {
  const error = new RemoteProtocolError(
    { code: 'write_not_applied', message: 'Held for case C-7', retryable: false, refusal: { kind: 'LegalHold', fields: { caseId: 'C-7' } } },
    'updateRecord',
  );
  expect(adapterErrorOf(error)).toEqual({
    kind: 'adapter_error',
    message: 'Remote adapter error for method "updateRecord": write_not_applied (LegalHold) — Held for case C-7',
    name: 'RemoteProtocolError',
    detail: { code: 'write_not_applied', refusal: { kind: 'LegalHold', message: 'Held for case C-7', fields: { caseId: 'C-7' } } },
  });
});

test('a thrown WriteRefusedError reaches the engine with code and refusal', () => {
  expect(inProcess(refused())).toEqual({
    kind: 'adapter_error',
    message: 'write_not_applied (LegalHold) — Held for case C-7',
    name: 'WriteRefusedError',
    detail: { code: 'write_not_applied', refusal: { kind: 'LegalHold', message: 'Held for case C-7', fields: { caseId: 'C-7' } } },
  });
});

test('a remote failure with no refusal reads as today, with its code', () => {
  const error = new RemoteProtocolError({ code: 'write_not_applied', message: 'Slow down', retryable: false }, 'updateRecord');
  expect(adapterErrorOf(error)).toEqual({
    kind: 'adapter_error',
    message: 'Remote adapter error for method "updateRecord": write_not_applied — Slow down',
    name: 'RemoteProtocolError',
    detail: { code: 'write_not_applied' },
  });
});

describe('what a host drops from a refusal', () => {
  const remote = (refusal: unknown) => adapterErrorOf(new RemoteProtocolError({ code: 'write_not_applied', message: 'Slow down', retryable: false, refusal }, 'updateRecord')).detail;
  test.each([
    ['one with no text kind', { kind: 7 }],
    ['one with an empty kind', { kind: '' }],
    ['one that is a list', ['LegalHold']],
    ['one that is text', 'LegalHold'],
    ['null', null],
  ])('%s is not passed on: the failure is a plain not applied', (_, refusal) => {
    expect(remote(refusal)).toEqual({ code: 'write_not_applied' });
  });

  test.each([
    ['not an object', 'C-7'],
    ['a list', ['C-7']],
    ['null', null],
    ['absent', undefined],
  ])('fields that are %s become {}', (_, fields) => {
    expect(remote({ kind: 'LegalHold', fields })).toEqual({ code: 'write_not_applied', refusal: { kind: 'LegalHold', message: 'Slow down', fields: {} } });
  });
});

// A module's own subclass names itself: the host cannot ask the kit "instance
// of", so the kit's classes say which outcome they are by a member.
class StageLocked extends WriteNotAppliedError {
  constructor() {
    super('Stage locked');
    this.name = 'StageLocked';
  }
}
class Unsent extends WriteMayHaveAppliedError {
  constructor() {
    super('Unsent');
    this.name = 'Unsent';
  }
}
class OnHold extends WriteRefusedError {
  constructor() {
    super({ kind: 'LegalHold', message: 'Held for case C-7', fields: { caseId: 'C-7' } });
    this.name = 'OnHold';
  }
}

// A real kit class, thrown as it is and under one plain wrapper: the host
// reads the code and the refusal with the rule the kit answers by, so the
// engine is handed the same detail either way.
describe.each([
  ['WriteRefusedError', refused, { code: 'write_not_applied', refusal: { kind: 'LegalHold', message: 'Held for case C-7', fields: { caseId: 'C-7' } } }],
  ['WriteNotAppliedError', () => new WriteNotAppliedError('Slow down'), { code: 'write_not_applied' }],
  ['WriteMayHaveAppliedError', () => new WriteMayHaveAppliedError('Lost the answer'), { code: 'write_may_have_applied' }],
  ['subclass of WriteRefusedError under its own name', () => new OnHold(), { code: 'write_not_applied', refusal: { kind: 'LegalHold', message: 'Held for case C-7', fields: { caseId: 'C-7' } } }],
  ['subclass of WriteNotAppliedError under its own name', () => new StageLocked(), { code: 'write_not_applied' }],
  ['subclass of WriteMayHaveAppliedError under its own name', () => new Unsent(), { code: 'write_may_have_applied' }],
])('a thrown %s', (_, make, detail) => {
  test('carries its code and refusal in process', () => {
    expect(inProcess(make()).detail).toEqual(detail);
  });

  test('is handed on as the same detail in process and over the wire', () => {
    expect(inProcess(make()).detail).toEqual(overTheWire(make()).detail);
  });

  test('under a module’s own wrapping error, is handed on as the same detail in process and over the wire', () => {
    const wrapped = () => new Error('Airtable PATCH failed', { cause: make() });
    expect(inProcess(wrapped()).detail).toEqual(detail);
    expect(inProcess(wrapped()).detail).toEqual(overTheWire(wrapped()).detail);
  });
});

describe('an error that is no kit class', () => {
  test('a copy of the kit with no such member is still known by its name', () => {
    expect(inProcess(Object.assign(new Error('Lost the answer'), { name: 'WriteMayHaveAppliedError' })).detail).toEqual({ code: 'write_may_have_applied' });
    expect(inProcess(Object.assign(new Error('Slow down'), { name: 'WriteNotAppliedError' })).detail).toEqual({ code: 'write_not_applied' });
  });
});

describe('an error thrown in process that is no write error', () => {
  test('keeps the code it carries and nothing else, as before', () => {
    expect(adapterErrorOf(Object.assign(new Error('socket hang up'), { code: 'ECONNRESET', status: 502 }))).toEqual({
      kind: 'adapter_error',
      message: 'socket hang up',
      detail: { status: 502, code: 'ECONNRESET' },
    });
  });

  test('is not read as a remote answer because it carries an object member named error', () => {
    const vendor = Object.assign(new Error('Vendor failed'), { error: { code: 'invalid_grant', message: 'inner', refusal: { kind: 'LegalHold' } } });
    expect(adapterErrorOf(vendor)).toEqual({ kind: 'adapter_error', message: 'Vendor failed' });
    const coded = Object.assign(new Error('Vendor failed'), { code: 'E_OWN', error: { code: 'invalid_grant' } });
    expect(adapterErrorOf(coded).detail).toEqual({ code: 'E_OWN' });
  });
});
