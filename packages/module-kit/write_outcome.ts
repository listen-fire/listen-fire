// Two kinds of failed write a module tells its host apart: a person deciding
// whether running again is safe needs to know which one it was.

export interface WriteErrorOptions {
  cause?: unknown;
  status?: number;
}

/** The vendor refused the write, or it never reached the vendor: nothing
 *  changed there, and sending it again is safe. Answers `write_not_applied`. */
export class WriteNotAppliedError extends Error {
  /** The vendor's last answer, when it gave one. */
  readonly status: number | undefined;
  constructor(message: string, options?: WriteErrorOptions) {
    super(message, options?.cause === undefined ? undefined : { cause: options.cause });
    this.name = 'WriteNotAppliedError';
    this.status = options?.status;
  }
}

/** The write may have been applied (its answer was lost, or it failed in a way
 *  that does not say): sending it again may apply it twice. Answers
 *  `write_may_have_applied`. */
export class WriteMayHaveAppliedError extends Error {
  /** The vendor's last answer, when it gave one. */
  readonly status: number | undefined;
  constructor(message: string, options?: WriteErrorOptions) {
    super(message, options?.cause === undefined ? undefined : { cause: options.cause });
    this.name = 'WriteMayHaveAppliedError';
    this.status = options?.status;
  }
}
