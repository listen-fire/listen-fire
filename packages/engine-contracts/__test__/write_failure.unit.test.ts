// The one rule that reads a failed write: by the outcome member the kit's
// classes carry, else by the class name of an older copy of the kit.

import { WRITE_MAY_HAVE_APPLIED_CODE, WRITE_NOT_APPLIED_CODE, WRITE_OUTCOME_MEMBER, writeFailureUnder } from '../protocol';

const held = { kind: 'LegalHold', fields: { caseId: 'C-7' } };

test('an object that says its outcome is read by it, whatever it names itself', () => {
  expect(writeFailureUnder({ name: 'DealLocked', message: 'locked', [WRITE_OUTCOME_MEMBER]: 'refused', refusal: held })).toEqual({
    code: WRITE_NOT_APPLIED_CODE,
    refusal: { kind: 'LegalHold', message: 'locked', fields: { caseId: 'C-7' } },
  });
  expect(writeFailureUnder({ name: 'Unsent', [WRITE_OUTCOME_MEMBER]: 'may_have_applied' })).toEqual({ code: WRITE_MAY_HAVE_APPLIED_CODE });
  expect(writeFailureUnder({ name: 'StageLocked', [WRITE_OUTCOME_MEMBER]: 'not_applied' })).toEqual({ code: WRITE_NOT_APPLIED_CODE });
});

test('a plain object with only the right name still matches', () => {
  expect(writeFailureUnder({ name: 'WriteNotAppliedError' })).toEqual({ code: WRITE_NOT_APPLIED_CODE });
  expect(writeFailureUnder({ name: 'WriteMayHaveAppliedError' })).toEqual({ code: WRITE_MAY_HAVE_APPLIED_CODE });
});

test('the member wins over the name, and an unknown member falls back to the name', () => {
  expect(writeFailureUnder({ name: 'WriteNotAppliedError', [WRITE_OUTCOME_MEMBER]: 'may_have_applied' })).toEqual({ code: WRITE_MAY_HAVE_APPLIED_CODE });
  expect(writeFailureUnder({ name: 'WriteMayHaveAppliedError', [WRITE_OUTCOME_MEMBER]: 'nonsense' })).toEqual({ code: WRITE_MAY_HAVE_APPLIED_CODE });
});

test('no member and no known name is no write failure', () => {
  expect(writeFailureUnder({ name: 'Error' })).toBeUndefined();
  expect(writeFailureUnder(new Error('x'))).toBeUndefined();
});
