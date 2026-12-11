// What a failed adapter call hands the engine: the module's code, and, when a
// module refused a write with a kind, that refusal as the module sent it. The
// host copies and judges nothing.

import { RemoteProtocolError } from '../../protocol/client';
import { adapterErrorOf } from '../adapter_table';

/** An in-process module's error: the kit's `WriteRefusedError` carries these members. */
function refusedInProcess(): Error {
  return Object.assign(new Error('Held for case C-7'), { name: 'WriteRefusedError', code: 'write_not_applied', refusal: { kind: 'LegalHold', fields: { caseId: 'C-7' } } });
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
  expect(adapterErrorOf(refusedInProcess())).toEqual({
    kind: 'adapter_error',
    message: 'write_not_applied (LegalHold) — Held for case C-7',
    name: 'WriteRefusedError',
    detail: { code: 'write_not_applied', refusal: { kind: 'LegalHold', message: 'Held for case C-7', fields: { caseId: 'C-7' } } },
  });
});

test('a thrown WriteNotAppliedError reaches the engine as today', () => {
  const error = Object.assign(new Error('Slow down'), { name: 'WriteNotAppliedError', code: 'write_not_applied' });
  expect(adapterErrorOf(error)).toEqual({ kind: 'adapter_error', message: 'Slow down', name: 'WriteNotAppliedError', detail: { code: 'write_not_applied' } });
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

test('a refusal that names no text kind is passed as no refusal', () => {
  const error = new RemoteProtocolError({ code: 'write_not_applied', message: 'Slow down', retryable: false, refusal: { kind: 7 } }, 'updateRecord');
  expect(adapterErrorOf(error).detail).toEqual({ code: 'write_not_applied' });
});
