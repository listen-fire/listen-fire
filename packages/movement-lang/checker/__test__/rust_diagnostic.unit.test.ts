// A diagnostic from the Rust checker as the TypeScript reads it: a resume's
// check marks an error in code the run has passed (`past`), and the reader
// keeps the mark.

import { diagnosticOf } from '../rust_checker';

const span = { start: { line: 4, col: 3 }, end: { line: 4, col: 9 } };

describe('a diagnostic from the Rust checker', () => {
  it('keeps the mark of code the run has passed', () => {
    expect(diagnosticOf({ code: 'MOV_ENUM_UNKNOWN_VALUE', message: 'm', span, past: true })).toEqual({ code: 'MOV_ENUM_UNKNOWN_VALUE', message: 'm', span, past: true });
  });

  it('has no mark when none is written', () => {
    expect(diagnosticOf({ code: 'MOV_ENUM_UNKNOWN_VALUE', message: 'm', span })).not.toHaveProperty('past');
    expect(diagnosticOf({ code: 'MOV_ENUM_UNKNOWN_VALUE', message: 'm', span, past: false })).not.toHaveProperty('past');
  });
});
