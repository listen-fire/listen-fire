// Two kinds of failed write a module tells its host apart: a person deciding
// whether running again is safe needs to know which one it was.

/** The vendor refused the write, or it never reached the vendor: nothing
 *  changed there, and sending it again is safe. Answers `write_not_applied`. */
export class WriteNotAppliedError extends Error {
  constructor(message: string, options?: { cause?: unknown }) {
    super(message, options);
    this.name = 'WriteNotAppliedError';
  }
}

/** The write may have been applied (its answer was lost, or it failed in a way
 *  that does not say): sending it again may apply it twice. Answers
 *  `write_may_have_applied`. */
export class WriteMayHaveAppliedError extends Error {
  constructor(message: string, options?: { cause?: unknown }) {
    super(message, options);
    this.name = 'WriteMayHaveAppliedError';
  }
}
