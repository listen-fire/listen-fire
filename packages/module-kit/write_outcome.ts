// Two kinds of failed write a module tells its host apart: a person deciding
// whether running again is safe needs to know which one it was.

import type { WriteOutcome } from 'engine-contracts';

export interface WriteErrorOptions {
  cause?: unknown;
  status?: number;
}

/** The vendor refused the write, or it never reached the vendor: nothing
 *  changed there, and sending it again is safe. Answers `write_not_applied`. */
export class WriteNotAppliedError extends Error {
  /** The vendor's last answer, when it gave one. */
  readonly status: number | undefined;
  /** Which outcome this is, for a host that cannot ask "instance of": a subclass has it under any name. */
  readonly writeOutcome: WriteOutcome = 'not_applied';
  constructor(message: string, options?: WriteErrorOptions) {
    super(message, options?.cause === undefined ? undefined : { cause: options.cause });
    this.name = 'WriteNotAppliedError';
    this.status = options?.status;
  }
}

/** The vendor refused the write for a reason a program may handle, named by a
 *  `kind` the module declared on the record type (`refusals` on its
 *  descriptor): it is a write that was not applied, and answers
 *  `write_not_applied` with the kind and the fields beside the code. */
export class WriteRefusedError extends WriteNotAppliedError {
  readonly code = 'write_not_applied';
  override readonly writeOutcome: WriteOutcome = 'refused';
  readonly refusal: { kind: string; fields: Record<string, unknown> };
  constructor(refusal: { kind: string; message: string; fields?: Record<string, unknown> }, options?: WriteErrorOptions) {
    super(refusal.message, options);
    this.name = 'WriteRefusedError';
    this.refusal = { kind: refusal.kind, fields: refusal.fields ?? {} };
  }
}

/** The write may have been applied (its answer was lost, or it failed in a way
 *  that does not say): sending it again may apply it twice. Answers
 *  `write_may_have_applied`. */
export class WriteMayHaveAppliedError extends Error {
  /** The vendor's last answer, when it gave one. */
  readonly status: number | undefined;
  /** Which outcome this is, for a host that cannot ask "instance of": a subclass has it under any name. */
  readonly writeOutcome: WriteOutcome = 'may_have_applied';
  constructor(message: string, options?: WriteErrorOptions) {
    super(message, options?.cause === undefined ? undefined : { cause: options.cause });
    this.name = 'WriteMayHaveAppliedError';
    this.status = options?.status;
  }
}
